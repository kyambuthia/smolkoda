mod config;
mod feed;
mod looper;
mod presets;
mod router;
mod setup;
mod tools;
mod ui;
mod voice;

use std::io::{self, IsTerminal};
use std::path::Path;

use config::{Config, Overrides, Profile, Settings};
use feed::{Block, Feed};
use looper::Looper;
use presets::{Auth, PRESETS};
use router::Router;

#[derive(Default)]
struct Args {
    prompt: Vec<String>,
    setup: bool,
    list_providers: bool,
    provider: Option<String>,
    model: Option<String>,
    base_url: Option<String>,
    api_key: Option<String>,
    protocol: Option<String>,
    auth: Option<String>,
    max_tokens: Option<u32>,
    temperature: Option<f64>,
    test: bool,
    config: Option<String>,
    help: bool,
    version: bool,
}

fn main() {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let args = match parse_args() {
        Ok(args) => args,
        Err(err) => {
            eprintln!("{err}");
            print_usage();
            std::process::exit(2);
        }
    };
    if args.help {
        print_usage();
        return;
    }
    if args.version {
        println!("smolkoda {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let path = config::config_path(args.config.as_deref());
    let mut config = config::load_config(&path);

    if args.list_providers {
        print_providers(&path, &config);
        return;
    }

    let mut chosen_provider = args.provider.clone();
    let mut run_prompt = args.prompt.clone();

    if args.setup {
        let target_provider = chosen_provider
            .clone()
            .or_else(|| (!run_prompt.is_empty()).then(|| run_prompt.join("-")));
        let non_interactive = !io::stdin().is_terminal()
            || args.api_key.is_some()
            || args.model.is_some()
            || args.base_url.is_some();
        if let Some(provider) = target_provider.as_deref().filter(|_| non_interactive) {
            let result = if let Some(base_url) = args.base_url.as_deref() {
                setup::setup_custom_non_interactive(
                    &mut config,
                    &path,
                    provider,
                    base_url,
                    args.protocol.as_deref(),
                    args.auth.as_deref(),
                    args.api_key.as_deref(),
                    args.model.as_deref(),
                )
            } else {
                setup::setup_preset_non_interactive(
                    &mut config,
                    &path,
                    provider,
                    args.api_key.as_deref(),
                    args.model.as_deref(),
                )
            };
            match result {
                Ok(model) => {
                    println!(
                        "{}Saved '{}' ({}) to {}{}",
                        ui::green(),
                        provider,
                        model,
                        path.display(),
                        ui::reset()
                    );
                    if !args.test {
                        return;
                    }
                    chosen_provider = config.active.clone();
                    run_prompt.clear();
                }
                Err(err) => {
                    ui::error(&err);
                    std::process::exit(1);
                }
            }
        } else {
            if !io::stdin().is_terminal() {
                eprintln!("setup needs an interactive terminal (or pass --provider NAME)");
                std::process::exit(1);
            }
            match setup::setup_wizard(&mut config, &path, target_provider.as_deref()) {
                Ok(true) => {
                    if !args.test {
                        let start_now = setup::ask("Start chatting now? (Y/n)", Some("y"));
                        if matches!(start_now.as_deref(), Some("n") | Some("N") | Some("no")) {
                            return;
                        }
                    }
                    chosen_provider = config.active.clone();
                    run_prompt.clear();
                }
                Ok(false) => std::process::exit(1),
                Err(err) => {
                    ui::error(&err);
                    std::process::exit(1);
                }
            }
        }
    }

    let first_run =
        config.active.is_none() && config.providers.is_empty() && chosen_provider.is_none();
    let mut name = config::pick_provider(&config, chosen_provider.as_deref());
    let overrides = Overrides {
        model: args.model.clone(),
        base_url: args.base_url.clone(),
        api_key: args.api_key.clone(),
        protocol: args.protocol.clone(),
        auth: args.auth.clone(),
        max_tokens: args.max_tokens,
        temperature: args.temperature,
    };

    let mut settings = match config::build_settings(&name, &config, &overrides) {
        Ok(settings) => settings,
        Err(err) => {
            ui::error(&err);
            std::process::exit(1);
        }
    };

    if settings.auth != Auth::None && settings.api_key.is_empty() {
        if io::stdin().is_terminal() && !args.test && run_prompt.is_empty() {
            let preferred = if first_run {
                println!(
                    "\n{}Welcome to smolkoda!{} {}Let's configure your first provider.{}",
                    ui::bold(),
                    ui::reset(),
                    ui::dim(),
                    ui::reset()
                );
                None
            } else {
                ui::warn(&format!("No API key for '{}'.", settings.name));
                Some(settings.name.as_str())
            };
            match setup::setup_wizard(&mut config, &path, preferred) {
                Ok(true) => {}
                Ok(false) => std::process::exit(1),
                Err(err) => {
                    ui::error(&err);
                    std::process::exit(1);
                }
            }
            name = config
                .active
                .clone()
                .unwrap_or_else(|| settings.name.clone());
            settings = match config::build_settings(&name, &config, &overrides) {
                Ok(settings) => settings,
                Err(err) => {
                    ui::error(&err);
                    std::process::exit(1);
                }
            };
            if settings.auth != Auth::None && settings.api_key.is_empty() {
                ui::error("Still no API key; set one with --setup or an env var.");
                std::process::exit(1);
            }
        } else {
            let preset_id = config
                .providers
                .get(&settings.name)
                .and_then(|profile| profile.preset.as_deref())
                .unwrap_or(&settings.name);
            let env_hint = presets::find(preset_id)
                .filter(|preset| !preset.env.is_empty())
                .map(|preset| format!(" (e.g. {})", preset.env.join(", ")))
                .unwrap_or_default();
            ui::error(&format!(
                "no API key for '{}' — set an env var{} or run: smolkoda --setup --provider {} --api-key ...",
                settings.name, env_hint, settings.name
            ));
            std::process::exit(1);
        }
    }

    let router = build_router(&settings, &config);

    if args.test {
        std::process::exit(if test_connection(&router) { 0 } else { 1 });
    }

    let mut looper = Looper::new(router);
    if !run_prompt.is_empty() {
        let prompt = run_prompt.join(" ");
        if prompt.trim().is_empty() {
            ui::error("prompt cannot be empty");
            std::process::exit(2);
        }
        if let Err(err) = looper.run_turn(&prompt) {
            ui::error(&err);
            std::process::exit(1);
        }
        return;
    }

    if !io::stdin().is_terminal() {
        let mut piped = String::new();
        if let Err(err) = io::Read::read_to_string(&mut io::stdin(), &mut piped) {
            ui::error(&format!("failed to read stdin: {err}"));
            std::process::exit(1);
        }
        if piped.trim().is_empty() {
            ui::error("prompt cannot be empty");
            std::process::exit(2);
        }
        if let Err(err) = looper.run_turn(piped.trim()) {
            ui::error(&err);
            std::process::exit(1);
        }
        return;
    }

    repl(&mut looper, &mut config, &path);
}

fn build_router(settings: &Settings, config: &Config) -> Router {
    let mut routes = vec![settings.clone()];
    for fallback in &settings.fallbacks {
        if fallback == &settings.name {
            continue;
        }
        match config::build_settings(fallback, config, &Overrides::default()) {
            Ok(route) => routes.push(route),
            Err(err) => ui::warn(&format!("fallback '{fallback}' skipped: {err}")),
        }
    }
    Router::new(routes)
}

pub(crate) fn probe_connection(router: &Router) -> Result<String, String> {
    let settings = router.primary();
    let label = format!("testing {}", settings.name);
    let mut feed = Feed::default();
    feed.push_user("Reply with exactly: OK");
    let blocks = ui::busy(ui::AnimKind::Fetch, &label, || {
        router.complete_with_tools(&feed, "", Some(256), false)
    })?;
    let text = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ");
    Ok(if text.is_empty() {
        "connected".to_string()
    } else {
        format!("connected - {}", text.chars().take(80).collect::<String>())
    })
}

pub(crate) fn test_connection(router: &Router) -> bool {
    let settings = router.primary();
    ui::info(&format!(
        "testing {} ({}) -> {} ...",
        settings.name,
        settings.model,
        config::endpoint(settings)
    ));
    match probe_connection(router) {
        Ok(msg) => {
            println!("{}{}{}", ui::green(), msg, ui::reset());
            true
        }
        Err(err) => {
            ui::error(&format!("connection failed: {err}"));
            false
        }
    }
}

fn repl(looper: &mut Looper, config: &mut Config, path: &Path) {
    let mut dock = ui::PromptDock::new();
    {
        let settings = looper.router.primary();
        if dock.is_active() {
            dock.push(ui::FeedEntry::Banner {
                model: settings.model.clone(),
                provider: settings.name.clone(),
            });
        } else {
            ui::banner(&settings.model, &settings.name, &config::endpoint(settings));
        }
        dock.redraw(&settings.model);
    }

    loop {
        let active_model = looper.router.primary().model.clone();
        let Some(raw_line) = dock.read_line(&active_model) else {
            break;
        };
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "/quit" || line == "/exit" {
            break;
        }
        if line == "/clear" {
            looper.clear();
            if dock.is_active() {
                dock.clear_feed();
                dock.push(ui::FeedEntry::Info {
                    text: "Conversation cleared.".to_string(),
                    is_error: false,
                });
            } else {
                ui::info("Conversation cleared.");
            }
            continue;
        }
        if line == "/help" || line == "/?" {
            if dock.is_active() {
                dock.push(ui::FeedEntry::Info {
                    text: help_text(),
                    is_error: false,
                });
            } else {
                print_help();
            }
            continue;
        }
        if line == "/test" {
            dock.suspend();
            let result = probe_connection(&looper.router);
            dock.resume(&looper.router.primary().model);
            match result {
                Ok(msg) => {
                    if dock.is_active() {
                        dock.push(ui::FeedEntry::Info {
                            text: msg,
                            is_error: false,
                        });
                    } else {
                        println!("{}{}{}", ui::green(), msg, ui::reset());
                    }
                }
                Err(err) => {
                    let msg = format!("connection failed: {err}");
                    if dock.is_active() {
                        dock.push(ui::FeedEntry::Info {
                            text: msg,
                            is_error: true,
                        });
                    } else {
                        ui::error(&msg);
                    }
                }
            }
            continue;
        }
        if line == "/setup" || line.starts_with("/setup ") {
            let arg = line.strip_prefix("/setup").unwrap_or("").trim();
            let preferred = (!arg.is_empty()).then_some(arg);
            dock.suspend();
            let res = setup::setup_wizard(config, path, preferred);
            match res {
                Ok(true) => {
                    let active = config
                        .active
                        .clone()
                        .unwrap_or_else(|| looper.router.primary().name.clone());
                    match config::build_settings(&active, config, &Overrides::default()) {
                        Ok(settings) => {
                            looper.router = build_router(&settings, config);
                            dock.resume(&settings.model);
                            let msg =
                                format!("Active provider: {} ({})", settings.name, settings.model);
                            if dock.is_active() {
                                dock.push(ui::FeedEntry::Info {
                                    text: msg,
                                    is_error: false,
                                });
                            } else {
                                println!("{}{}{}", ui::green(), msg, ui::reset());
                            }
                        }
                        Err(err) => {
                            dock.resume(&looper.router.primary().model);
                            if dock.is_active() {
                                dock.push(ui::FeedEntry::Info {
                                    text: format!("error: {err}"),
                                    is_error: true,
                                });
                            } else {
                                ui::error(&err);
                            }
                        }
                    }
                }
                Ok(false) => {
                    dock.resume(&looper.router.primary().model);
                }
                Err(err) => {
                    dock.resume(&looper.router.primary().model);
                    if dock.is_active() {
                        dock.push(ui::FeedEntry::Info {
                            text: format!("error: {err}"),
                            is_error: true,
                        });
                    } else {
                        ui::error(&err);
                    }
                }
            }
            continue;
        }
        if line == "/config" {
            if dock.is_active() {
                dock.push(ui::FeedEntry::Info {
                    text: config_text(&looper.router, path),
                    is_error: false,
                });
            } else {
                print_config(&looper.router, path);
            }
            continue;
        }

        if line == "/voice" || line.starts_with("/voice ") {
            let argument = line.strip_prefix("/voice").unwrap_or("").trim();
            let seconds = if argument.is_empty() {
                voice::DEFAULT_RECORD_SECONDS
            } else {
                match argument.parse::<u64>() {
                    Ok(seconds @ 1..=60) => seconds,
                    _ => {
                        let msg = "Usage: /voice [seconds] (choose 1 to 60)";
                        if dock.is_active() {
                            dock.push(ui::FeedEntry::Info {
                                text: msg.to_string(),
                                is_error: true,
                            });
                        } else {
                            ui::warn(msg);
                        }
                        continue;
                    }
                }
            };
            dock.suspend();
            let result = voice::run(looper, config, seconds);
            dock.resume(&looper.router.primary().model);
            if let Err(err) = result {
                if dock.is_active() {
                    dock.push(ui::FeedEntry::Info {
                        text: format!("error: {err}"),
                        is_error: true,
                    });
                } else {
                    ui::error(&err);
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("/provider") {
            let argument = rest.trim();
            let current = looper.router.primary().name.clone();
            dock.suspend();
            let (target, force_setup) = if argument.is_empty() {
                if ui::can_select() {
                    let (items, targets) = switch_provider_items(config, &current);
                    let initial = targets
                        .iter()
                        .position(|target| target == &current)
                        .unwrap_or(0);
                    match ui::select("Switch or reconfigure provider", &items, initial) {
                        Some(index) => {
                            let chosen = targets[index].clone();
                            let reconfig = chosen == current;
                            (chosen, reconfig)
                        }
                        None => {
                            dock.resume(&looper.router.primary().model);
                            continue;
                        }
                    }
                } else {
                    print_providers(path, config);
                    match setup::ask("Switch to (blank to cancel)", None) {
                        Some(value) => {
                            let reconfig = value == current;
                            (value, reconfig)
                        }
                        None => {
                            dock.resume(&looper.router.primary().model);
                            continue;
                        }
                    }
                }
            } else if argument == "setup" {
                (current.clone(), true)
            } else if let Some(name) = argument.strip_suffix(" setup") {
                (name.trim().to_string(), true)
            } else {
                (argument.to_string(), false)
            };
            if target.is_empty() {
                dock.resume(&looper.router.primary().model);
                continue;
            }
            let switched = if force_setup {
                reconfigure_provider(&target, config, path)
            } else {
                switch_provider(&target, config, path)
            };
            match switched {
                Ok(settings) => {
                    looper.router = build_router(&settings, config);
                    dock.resume(&settings.model);
                    let msg = format!("Active provider: {} ({})", settings.name, settings.model);
                    if dock.is_active() {
                        dock.push(ui::FeedEntry::Info {
                            text: msg,
                            is_error: false,
                        });
                    } else {
                        println!("{}{}{}", ui::green(), msg, ui::reset());
                    }
                }
                Err(err) => {
                    dock.resume(&looper.router.primary().model);
                    if dock.is_active() {
                        dock.push(ui::FeedEntry::Info {
                            text: format!("error: {err}"),
                            is_error: true,
                        });
                    } else {
                        ui::error(&err);
                    }
                }
            }
            continue;
        }
        if line == "/model" || line.starts_with("/model ") {
            let argument = line.strip_prefix("/model").unwrap_or("").trim();
            if argument.is_empty() {
                dock.suspend();
                let result = ui::busy(ui::AnimKind::Fetch, "fetching models", || {
                    looper.router.available_models()
                });
                let mut status_msg: Option<(String, bool)> = None;
                match result {
                    Ok(models) if models.is_empty() => {
                        status_msg =
                            Some(("No models returned by the provider.".to_string(), false));
                    }
                    Ok(models) => {
                        let current = looper.router.primary().model.clone();
                        let selected = models
                            .iter()
                            .position(|model| model.id == current)
                            .unwrap_or(0);
                        if ui::can_select() {
                            if let Some(index) =
                                ui::select_model("Choose a model", &models, selected)
                            {
                                match set_model(looper, config, path, &models[index].id) {
                                    Ok(msg) => status_msg = Some((msg, false)),
                                    Err(err) => status_msg = Some((format!("error: {err}"), true)),
                                }
                            }
                        } else {
                            let mut lines = vec!["Models available from provider:".to_string()];
                            for model in &models {
                                let marker = if model.id == current { "*" } else { " " };
                                lines.push(format!("  {} {}", marker, model.display_label()));
                            }
                            lines.push("Set one with: /model MODEL_ID".to_string());
                            status_msg = Some((lines.join("\n"), false));
                        }
                    }
                    Err(err) => {
                        status_msg = Some((format!("could not load provider models: {err}"), true));
                    }
                }
                dock.resume(&looper.router.primary().model);
                if let Some((text, is_error)) = status_msg {
                    if dock.is_active() {
                        dock.push(ui::FeedEntry::Info { text, is_error });
                    } else if is_error {
                        ui::error(text.strip_prefix("error: ").unwrap_or(&text));
                    } else {
                        println!("{text}");
                    }
                }
                continue;
            }
            match set_model(looper, config, path, argument) {
                Ok(msg) => {
                    if dock.is_active() {
                        dock.push(ui::FeedEntry::Info {
                            text: msg,
                            is_error: false,
                        });
                    } else {
                        println!("{}{}{}", ui::green(), msg, ui::reset());
                    }
                }
                Err(err) => {
                    if dock.is_active() {
                        dock.push(ui::FeedEntry::Info {
                            text: format!("error: {err}"),
                            is_error: true,
                        });
                    } else {
                        ui::error(&err);
                    }
                }
            }
            continue;
        }
        if line == "/cost" {
            let needs_fetch = !looper.router.usage().has_reported_cost;
            if needs_fetch {
                dock.suspend();
            }
            let text = cost_text(&looper.router);
            if needs_fetch {
                dock.resume(&looper.router.primary().model);
            }
            if dock.is_active() {
                dock.push(ui::FeedEntry::Info {
                    text,
                    is_error: false,
                });
            } else {
                println!("{text}");
            }
            continue;
        }
        if line.starts_with('/') {
            if dock.is_active() {
                dock.push(ui::FeedEntry::Info {
                    text: "Unknown command. Try /help.".to_string(),
                    is_error: true,
                });
            } else {
                ui::warn("Unknown command. Try /help.");
            }
            continue;
        }
        if let Err(err) = looper.run_turn_with_dock(line, dock.is_active().then_some(&mut dock)) {
            if dock.is_active() {
                dock.push(ui::FeedEntry::Info {
                    text: format!("error: {err}"),
                    is_error: true,
                });
            } else {
                ui::error(&err);
            }
        }
    }
}

fn reconfigure_provider(name: &str, config: &mut Config, path: &Path) -> Result<Settings, String> {
    if presets::find(name).is_none() && !config.providers.contains_key(name) {
        return Err(format!("unknown provider '{name}'; try /provider"));
    }
    if !setup::setup_wizard(config, path, Some(name))? {
        return Err("cancelled".to_string());
    }
    let active = config.active.clone().unwrap_or_else(|| name.to_string());
    let settings = config::build_settings(&active, config, &Overrides::default())?;
    config.active = Some(settings.name.clone());
    config::save_config(path, config)?;
    Ok(settings)
}

fn switch_provider(name: &str, config: &mut Config, path: &Path) -> Result<Settings, String> {
    if presets::find(name).is_none() && !config.providers.contains_key(name) {
        return Err(format!("unknown provider '{name}'; try /provider"));
    }
    let mut settings = config::build_settings(name, config, &Overrides::default())?;
    if settings.auth != Auth::None && settings.api_key.is_empty() {
        ui::warn(&format!("No API key configured for '{name}'."));
        if !setup::setup_wizard(config, path, Some(name))? {
            return Err("cancelled".to_string());
        }
        let active = config.active.clone().unwrap_or_else(|| name.to_string());
        settings = config::build_settings(&active, config, &Overrides::default())?;
    }
    config.active = Some(settings.name.clone());
    config::save_config(path, config)?;
    Ok(settings)
}

fn set_model(
    looper: &mut Looper,
    config: &mut Config,
    path: &Path,
    model: &str,
) -> Result<String, String> {
    looper.router.primary_mut().model = model.to_string();
    let name = looper.router.primary().name.clone();
    let profile = config.providers.entry(name.clone()).or_insert_with(|| {
        let mut profile = Profile::default();
        if presets::find(&name).is_some() {
            profile.preset = Some(name.clone());
        }
        profile
    });
    profile.model = Some(model.to_string());
    config.active = Some(name);
    config::save_config(path, config)?;
    Ok(format!("Model set to {model}"))
}

fn switch_provider_items(config: &Config, current: &str) -> (Vec<String>, Vec<String>) {
    let mut items = Vec::new();
    let mut targets = Vec::new();

    for preset in PRESETS {
        if config.providers.contains_key(preset.id) {
            continue;
        }
        let marker = if preset.id == current { "*" } else { " " };
        let status = if preset.auth == Auth::None {
            " [local]"
        } else if presets::default_key_ref(Some(preset)).is_some() {
            " [env]"
        } else {
            ""
        };
        items.push(format!(
            "{} {:<11} {:<9} {}{}",
            marker,
            preset.id,
            preset.protocol.as_str(),
            preset.label,
            status
        ));
        targets.push(preset.id.to_string());
    }

    for (name, profile) in &config.providers {
        let marker = if name.as_str() == current { "*" } else { " " };
        items.push(format!(
            "{} {:<11} {:<12} {}",
            marker,
            name,
            profile.preset.as_deref().unwrap_or("custom"),
            profile.model.as_deref().unwrap_or("?")
        ));
        targets.push(name.clone());
    }

    (items, targets)
}

fn print_providers(path: &Path, config: &Config) {
    println!("{}Provider presets{}", ui::bold(), ui::reset());
    for preset in PRESETS {
        let marker = if config.active.as_deref() == Some(preset.id) {
            "*"
        } else {
            " "
        };
        let env = if preset.env.is_empty() {
            "-".to_string()
        } else {
            preset.env.join(", ")
        };
        println!(
            " {} {:<11} {:<9} {:<42} {}",
            marker,
            preset.id,
            preset.protocol.as_str(),
            preset.default_model,
            env
        );
    }
    if !config.providers.is_empty() {
        println!("\n{}Saved profiles{}", ui::bold(), ui::reset());
        for (name, profile) in &config.providers {
            let marker = if config.active.as_deref() == Some(name.as_str()) {
                "*"
            } else {
                " "
            };
            println!(
                " {} {:<11} preset: {:<11} model: {}",
                marker,
                name,
                profile.preset.as_deref().unwrap_or("custom"),
                profile.model.as_deref().unwrap_or("?")
            );
        }
    }
    println!("\n{}Config: {}{}", ui::dim(), path.display(), ui::reset());
    println!(
        "{}Add your own with: smolkoda --setup{}",
        ui::dim(),
        ui::reset()
    );
}

fn config_text(router: &Router, path: &Path) -> String {
    let settings = router.primary();
    [
        "Active route".to_string(),
        format!("  profile:  {}", settings.name),
        format!("  protocol: {}", settings.protocol.as_str()),
        format!("  base url: {}", settings.base_url),
        format!("  model:    {}", settings.model),
        format!(
            "  auth:     {} ({})",
            settings.auth.as_str(),
            config::mask_secret(&settings.api_key)
        ),
        format!("  max toks: {}", settings.max_tokens),
        format!("  routes:   {}", router.route_names().join(" -> ")),
        format!("  config:   {}", path.display()),
    ]
    .join("\n")
}

fn print_config(router: &Router, path: &Path) {
    println!("\n{}", config_text(router, path));
}

fn cost_text(router: &Router) -> String {
    let route = router.primary();
    let usage = router.usage();
    let mut lines = vec![
        format!("  provider: {}", route.name),
        format!("  model:    {}", route.model),
        format!(
            "  tokens:   {} in / {} out",
            usage.input_tokens, usage.output_tokens
        ),
    ];
    if usage.has_reported_cost {
        lines.push(format!(
            "  cost:     {}",
            router::format_usd(usage.reported_cost_usd)
        ));
        return lines.join("\n");
    }
    if let Ok(models) = ui::busy(ui::AnimKind::Fetch, "fetching pricing", || {
        router.available_models()
    }) {
        if let Some(pricing) = models
            .into_iter()
            .find(|model| model.id == route.model)
            .and_then(|model| model.pricing)
        {
            lines.push(format!("  rate:     {}", pricing.format_label()));
            let estimated = pricing.estimate_cost(usage.input_tokens, usage.output_tokens);
            lines.push(format!("  cost:     ~{}", router::format_usd(estimated)));
            return lines.join("\n");
        }
    }
    lines.push("  cost:     unavailable (provider did not report pricing)".to_string());
    lines.join("\n")
}

const REPL_COMMANDS: &[&str] = &[
    "  /provider [name]  open provider picker or switch",
    "  /setup [name]     run provider setup wizard",
    "  /test             test the active provider connection",
    "  /model [name]     choose a model or set its ID",
    "  /cost             show session token usage and cost",
    "  /config           show active route",
    "  /voice [seconds]  record a prompt and speak the reply",
    "  /clear            clear conversation",
    "  /help, /?         show this help",
    "  /quit, /exit      quit",
];

fn help_text() -> String {
    let mut lines = Vec::with_capacity(REPL_COMMANDS.len() + 1);
    lines.push("Commands");
    lines.extend_from_slice(REPL_COMMANDS);
    lines.join("\n")
}

fn print_help() {
    println!("{}Commands{}", ui::bold(), ui::reset());
    for line in REPL_COMMANDS {
        println!("{line}");
    }
}

fn print_usage() {
    println!(
        "smolkoda {} - tiny agentic coding harness\n",
        env!("CARGO_PKG_VERSION")
    );
    println!("USAGE:");
    println!("  smolkoda [OPTIONS] [PROMPT...]\n");
    println!("OPTIONS:");
    println!("  --setup [PROVIDER]      configure a provider (or interactive wizard)");
    println!("  --list-providers        list presets and saved profiles");
    println!("  --provider NAME         preset or saved profile");
    println!("  --model MODEL           override the model");
    println!("  --base-url URL          override the API base URL");
    println!("  --api-key KEY           override the API key");
    println!("  --protocol openai|anthropic");
    println!("  --auth bearer|api-key|x-api-key|none");
    println!("  --max-tokens N          override max output tokens");
    println!("  --temperature N         override temperature");
    println!("  --test                  test the provider and exit");
    println!("  --config PATH           config file path");
    println!("  -h, --help              show this help");
    println!("  -V, --version           show version\n");
    println!("ENV:");
    println!("  SMOLKODA_PROVIDER, SMOLKODA_MODEL, SMOLKODA_BASE_URL");
    println!("  SMOLKODA_API_KEY, SMOLKODA_PROTOCOL, SMOLKODA_AUTH, SMOLKODA_CONFIG");
    println!("  SMOLKODA_MAX_TOKENS, SMOLKODA_TEMPERATURE, SMOLKODA_TIMEOUT, SMOLKODA_MAX_STEPS");
}

fn parse_args() -> Result<Args, String> {
    parse_args_from(std::env::args().skip(1))
}

fn parse_args_from(mut iter: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args::default();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--" => {
                args.prompt.extend(iter);
                break;
            }
            "--setup" => args.setup = true,
            "--list-providers" => args.list_providers = true,
            "--test" => args.test = true,
            "--help" | "-h" => args.help = true,
            "--version" | "-V" => args.version = true,
            "--provider" => args.provider = Some(next_value(&mut iter, "--provider")?),
            "--model" => args.model = Some(next_value(&mut iter, "--model")?),
            "--base-url" => args.base_url = Some(next_value(&mut iter, "--base-url")?),
            "--api-key" => args.api_key = Some(next_value(&mut iter, "--api-key")?),
            "--protocol" => args.protocol = Some(next_value(&mut iter, "--protocol")?),
            "--auth" => args.auth = Some(next_value(&mut iter, "--auth")?),
            "--max-tokens" => {
                args.max_tokens = Some(parse_positive_u32(&next_value(&mut iter, "--max-tokens")?)?)
            }
            "--temperature" => {
                args.temperature = Some(parse_non_negative_f64(&next_value(
                    &mut iter,
                    "--temperature",
                )?)?)
            }
            "--config" => args.config = Some(next_value(&mut iter, "--config")?),
            _ => {
                if let Some(value) = arg.strip_prefix("--setup=") {
                    if value.trim().is_empty() {
                        return Err("--setup= needs a provider name".to_string());
                    }
                    args.setup = true;
                    args.provider = Some(value.to_string());
                } else if let Some(value) = arg.strip_prefix("--provider=") {
                    args.provider = Some(value.to_string());
                } else if let Some(value) = arg.strip_prefix("--model=") {
                    args.model = Some(value.to_string());
                } else if let Some(value) = arg.strip_prefix("--base-url=") {
                    args.base_url = Some(value.to_string());
                } else if let Some(value) = arg.strip_prefix("--api-key=") {
                    args.api_key = Some(value.to_string());
                } else if let Some(value) = arg.strip_prefix("--protocol=") {
                    args.protocol = Some(value.to_string());
                } else if let Some(value) = arg.strip_prefix("--auth=") {
                    args.auth = Some(value.to_string());
                } else if let Some(value) = arg.strip_prefix("--max-tokens=") {
                    args.max_tokens = Some(parse_positive_u32(value)?);
                } else if let Some(value) = arg.strip_prefix("--temperature=") {
                    args.temperature = Some(parse_non_negative_f64(value)?);
                } else if let Some(value) = arg.strip_prefix("--config=") {
                    args.config = Some(value.to_string());
                } else if arg.starts_with('-') {
                    return Err(format!("unknown option '{arg}'"));
                } else {
                    args.prompt.push(arg);
                }
            }
        }
    }
    Ok(args)
}

fn parse_positive_u32(value: &str) -> Result<u32, String> {
    let n: u32 = value
        .parse()
        .map_err(|_| "--max-tokens must be a positive integer".to_string())?;
    if n == 0 {
        return Err("--max-tokens must be greater than 0".to_string());
    }
    Ok(n)
}

fn parse_non_negative_f64(value: &str) -> Result<f64, String> {
    let t: f64 = value
        .parse()
        .map_err(|_| "--temperature must be a finite non-negative number".to_string())?;
    if !t.is_finite() || t < 0.0 {
        return Err("--temperature must be a finite non-negative number".to_string());
    }
    Ok(t)
}

fn next_value(iter: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    iter.next().ok_or_else(|| format!("{flag} needs a value"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn parse_args_supports_end_of_options_marker() {
        let args = parse_args_from(
            ["--provider", "openai", "--", "--not-a-flag", "hello"]
                .into_iter()
                .map(str::to_string),
        )
        .unwrap();
        assert_eq!(args.provider.as_deref(), Some("openai"));
        assert_eq!(args.prompt, vec!["--not-a-flag", "hello"]);
    }

    #[test]
    fn set_model_preserves_custom_profile_without_preset() {
        let dir = std::env::temp_dir().join(format!("smolkoda-main-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");

        let mut config = Config::default();
        config.providers.insert(
            "openai".to_string(),
            Profile {
                base_url: Some("http://localhost:8080/v1".to_string()),
                model: Some("local-a".to_string()),
                ..Profile::default()
            },
        );
        let settings = Settings {
            name: "openai".to_string(),
            protocol: presets::Protocol::OpenAi,
            base_url: "http://localhost:8080/v1".to_string(),
            model: "local-a".to_string(),
            api_key: String::new(),
            auth: Auth::None,
            headers: Vec::new(),
            max_tokens: 8192,
            max_tokens_param: "max_tokens".to_string(),
            temperature: None,
            timeout: Duration::from_secs(30),
            fallbacks: Vec::new(),
        };
        let mut looper = Looper::new(Router::new(vec![settings]));

        set_model(&mut looper, &mut config, &path, "local-b").unwrap();
        let saved = config.providers.get("openai").unwrap();
        assert_eq!(saved.preset, None);
        assert_eq!(saved.model.as_deref(), Some("local-b"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_args_validates_max_tokens_and_temperature() {
        assert!(parse_args_from(["--max-tokens", "0"].into_iter().map(str::to_string)).is_err());
        assert!(parse_args_from(["--max-tokens=0"].into_iter().map(str::to_string)).is_err());
        assert!(parse_args_from(["--temperature", "nan"].into_iter().map(str::to_string)).is_err());
        assert!(parse_args_from(["--temperature=inf"].into_iter().map(str::to_string)).is_err());
        assert!(
            parse_args_from(["--temperature", "-0.5"].into_iter().map(str::to_string)).is_err()
        );
        let ok = parse_args_from(
            ["--max-tokens", "128", "--temperature", "0.0"]
                .into_iter()
                .map(str::to_string),
        )
        .unwrap();
        assert_eq!(ok.max_tokens, Some(128));
        assert_eq!(ok.temperature, Some(0.0));
    }

    #[test]
    fn parse_args_supports_setup_with_positional_provider() {
        let parsed = parse_args_from(["--setup", "opencode"].into_iter().map(str::to_string))
            .expect("should parse --setup opencode");
        assert!(parsed.setup);
        assert_eq!(parsed.prompt, vec!["opencode".to_string()]);
    }

    #[test]
    fn parse_args_supports_setup_equals_provider() {
        let parsed = parse_args_from(["--setup=opencode"].into_iter().map(str::to_string))
            .expect("should parse --setup=opencode");
        assert!(parsed.setup);
        assert_eq!(parsed.provider.as_deref(), Some("opencode"));
        assert!(parsed.prompt.is_empty());

        assert!(parse_args_from(["--setup="].into_iter().map(str::to_string)).is_err());
    }
}
