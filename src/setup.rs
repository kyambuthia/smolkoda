use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::time::Duration;

use crate::config::{self, Config};
use crate::presets::{self, Auth, Protocol, PRESETS};
use crate::router::{ModelInfo, Router};
use crate::ui;

pub fn setup_wizard(
    config: &mut Config,
    path: &Path,
    preferred: Option<&str>,
) -> Result<bool, String> {
    let preferred_profile = preferred
        .filter(|name| config.providers.contains_key(*name))
        .map(str::to_string);
    let preferred_preset = preferred_profile
        .as_ref()
        .and_then(|name| config.providers.get(name))
        .and_then(|profile| profile.preset.clone());
    let preferred_id = preferred_preset.as_deref().or(preferred);

    println!("\n{}smolkoda provider setup{}", ui::bold(), ui::reset());
    println!(
        "{}Choose a provider, paste its API key, then select a model.{}",
        ui::dim(),
        ui::reset()
    );
    println!("{}Config: {}{}\n", ui::dim(), path.display(), ui::reset());

    let direct_preset_choice = preferred_id
        .and_then(|id| PRESETS.iter().position(|preset| preset.id == id))
        .map(|index| (index + 1).to_string());

    let choice = if let Some(choice) = direct_preset_choice {
        choice
    } else {
        let items = provider_items(config);
        let active_index = config.active.as_deref().and_then(|name| {
            let preset = config
                .providers
                .get(name)
                .and_then(|profile| profile.preset.as_deref())
                .unwrap_or(name);
            PRESETS.iter().position(|candidate| candidate.id == preset)
        });
        let default_index = preferred_id
            .and_then(|id| PRESETS.iter().position(|preset| preset.id == id))
            .or_else(|| {
                PRESETS
                    .iter()
                    .position(|preset| presets::default_key_ref(Some(preset)).is_some())
            })
            .or(active_index)
            .unwrap_or(0);
        if ui::can_select() {
            match ui::select("Choose a provider", &items, default_index) {
                Some(index) if index == PRESETS.len() => "0".to_string(),
                Some(index) => (index + 1).to_string(),
                None => return Ok(false),
            }
        } else {
            for (index, item) in items.iter().enumerate() {
                if index == PRESETS.len() {
                    println!("   0. {item}");
                } else {
                    println!("  {:2}. {item}", index + 1);
                }
            }
            let default_choice = (default_index + 1).to_string();
            match ask("Provider", Some(&default_choice)) {
                Some(choice) => choice,
                None => return Ok(false),
            }
        }
    };

    let mut headers: BTreeMap<String, String> = BTreeMap::new();
    let (preset_id, protocol, base_url, auth, key, model, default_name) = if choice == "0" {
        let protocol_text = match ask("Protocol (openai/anthropic)", Some("openai")) {
            Some(value) => value,
            None => return Ok(false),
        };
        let protocol = Protocol::parse(&protocol_text)
            .ok_or_else(|| format!("invalid protocol '{protocol_text}'"))?;
        let base_url = match ask("Base URL", None) {
            Some(value) if !value.is_empty() => value,
            _ => return Ok(false),
        };
        let auth_text = match ask(
            "Auth header (bearer/api-key/x-api-key/none)",
            Some("bearer"),
        ) {
            Some(value) => value,
            None => return Ok(false),
        };
        let auth = Auth::parse(&auth_text).ok_or_else(|| format!("invalid auth '{auth_text}'"))?;
        let key = if auth == Auth::None {
            String::new()
        } else {
            match ask_secret("Paste API key (hidden; or env:VAR)", None) {
                Some(value) => value,
                None => return Ok(false),
            }
        };
        if let Some(raw_headers) = ask("Extra headers as JSON (optional)", None) {
            if !raw_headers.is_empty() {
                match serde_json::from_str::<BTreeMap<String, String>>(&raw_headers) {
                    Ok(parsed) => headers = parsed,
                    Err(_) => ui::warn("Invalid headers JSON; skipped."),
                }
            }
        }
        let model_headers: Vec<(String, String)> = headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        let available_models = discover_models(&base_url, auth, &key, &model_headers);
        let model = match ask_model(None, available_models.as_deref()) {
            Some(value) if !value.is_empty() => value,
            _ => return Ok(false),
        };
        let default_name = preferred_profile
            .clone()
            .unwrap_or_else(|| "custom".to_string());
        (None, protocol, base_url, auth, key, model, default_name)
    } else {
        let index = choice
            .parse::<usize>()
            .ok()
            .and_then(|value| value.checked_sub(1))
            .filter(|index| *index < PRESETS.len());
        let preset = match index {
            Some(index) => &PRESETS[index],
            None => {
                ui::warn("Invalid choice.");
                return Ok(false);
            }
        };
        println!(
            "\n{}{} - {} - {}{}",
            ui::dim(),
            preset.label,
            preset.protocol.as_str(),
            preset.base_url,
            ui::reset()
        );
        if !preset.note.is_empty() {
            println!("{}{}{}", ui::dim(), preset.note, ui::reset());
        }
        if !preset.models.is_empty() {
            println!(
                "{}models: {}{}",
                ui::dim(),
                preset.models.join(", "),
                ui::reset()
            );
        }
        let base_url = preset.base_url.to_string();
        let existing_key = preferred_profile
            .as_deref()
            .and_then(|name| config.providers.get(name))
            .and_then(|profile| profile.api_key.as_deref())
            .filter(|raw| !raw.trim().is_empty())
            .map(str::to_string);
        let key = if preset.auth == Auth::None {
            println!("{}No API key needed.{}", ui::dim(), ui::reset());
            String::new()
        } else if let Some(key_ref) = presets::default_key_ref(Some(preset)) {
            let env_name = key_ref.strip_prefix("env:").unwrap_or("provider key");
            println!(
                "{}Using {env_name} from the environment.{}",
                ui::dim(),
                ui::reset()
            );
            key_ref
        } else if let Some(saved) = existing_key {
            match ask_secret("Paste API key (hidden; Enter keeps existing)", None) {
                Some(value) if value.is_empty() => saved,
                Some(value) => value,
                None => return Ok(false),
            }
        } else {
            let env_hint = preset.env.first().copied().unwrap_or("VAR");
            let prompt = if preset.id == "opencode" {
                format!("Paste API key (hidden; Enter for free/public, or env:{env_hint})")
            } else {
                format!("Paste API key (hidden; or env:{env_hint})")
            };
            match ask_secret(&prompt, None) {
                Some(value) if value.is_empty() && preset.id == "opencode" => {
                    println!(
                        "{}Using public access for OpenCode Zen free models.{}",
                        ui::dim(),
                        ui::reset()
                    );
                    "public".to_string()
                }
                Some(value) => value,
                None => return Ok(false),
            }
        };
        let model_headers: Vec<(String, String)> = preset
            .headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let available_models = discover_models(&base_url, preset.auth, &key, &model_headers)
            .filter(|models| !models.is_empty())
            .or_else(|| {
                (!preset.models.is_empty()).then(|| {
                    let mut models: Vec<ModelInfo> = preset
                        .models
                        .iter()
                        .map(|model| ModelInfo {
                            id: (*model).to_string(),
                            pricing: None,
                        })
                        .collect();
                    if !crate::router::is_local_url(&base_url) {
                        crate::router::enrich_pricing_from_public_catalog(&mut models);
                    }
                    models
                })
            });
        let model = match ask_model(Some(preset.default_model), available_models.as_deref()) {
            Some(value) if !value.is_empty() => value,
            _ => return Ok(false),
        };
        let default_name = if preferred_preset.as_deref() == Some(preset.id) {
            preferred_profile
                .clone()
                .unwrap_or_else(|| preset.id.to_string())
        } else {
            preset.id.to_string()
        };
        (
            Some(preset.id),
            preset.protocol,
            base_url,
            preset.auth,
            key,
            model,
            default_name,
        )
    };

    let is_preset = preset_id.is_some();
    let name = if is_preset {
        default_name
    } else {
        match ask("Profile name", Some(&default_name)) {
            Some(value) if !value.is_empty() => value,
            _ => return Ok(false),
        }
    };
    if config.providers.contains_key(&name) {
        let confirm = ask(
            &format!("Profile '{name}' exists; overwrite? (Y/n)"),
            Some("y"),
        );
        if matches!(confirm.as_deref(), Some("n") | Some("N") | Some("no")) {
            return Ok(false);
        }
    }

    let mut profile = config.providers.get(&name).cloned().unwrap_or_default();
    profile.model = Some(model);
    profile.base_url = Some(base_url);
    profile.api_key = Some(key.clone());
    profile.max_tokens_param = None;
    if let Some(preset_id) = preset_id {
        profile.preset = Some(preset_id.to_string());
        profile.protocol = None;
        profile.auth = None;
        if let Some(preset) = presets::find(preset_id) {
            if auth != preset.auth {
                profile.auth = Some(auth.as_str().to_string());
            }
            if protocol != preset.protocol {
                profile.protocol = Some(protocol.as_str().to_string());
            }
        }
    } else {
        profile.preset = None;
        profile.protocol = Some(protocol.as_str().to_string());
        profile.auth = Some(auth.as_str().to_string());
    }
    if !headers.is_empty() {
        profile.headers = headers;
    }

    config.providers.insert(name.clone(), profile);
    config.active = Some(name.clone());
    config::save_config(path, config)?;
    println!(
        "\n{}Saved profile '{}' to {}{}",
        ui::green(),
        name,
        path.display(),
        ui::reset()
    );

    let missing_key = auth != Auth::None && config::resolve_secret(&key).is_empty();
    if missing_key {
        ui::warn("No API key found; set it before chatting.");
    } else if matches!(
        ask("Test connection now? (Y/n)", Some("y")).as_deref(),
        Some("y") | Some("Y") | Some("yes")
    ) {
        test_profile(config, &name);
    }
    Ok(true)
}

fn provider_items(config: &Config) -> Vec<String> {
    let mut items: Vec<String> = PRESETS
        .iter()
        .map(|preset| {
            let active = if config.active.as_deref() == Some(preset.id) {
                " *"
            } else {
                ""
            };
            let status = if preset.auth == Auth::None {
                " [local]"
            } else if presets::default_key_ref(Some(preset)).is_some() {
                " [env]"
            } else if config
                .providers
                .get(preset.id)
                .and_then(|profile| profile.api_key.as_deref())
                .is_some_and(|key| !key.trim().is_empty())
            {
                " [saved]"
            } else {
                ""
            };
            format!(
                "{:<11} {:<9} {}{}{}",
                preset.id,
                preset.protocol.as_str(),
                preset.label,
                status,
                active
            )
        })
        .collect();
    items.push(format!(
        "{:<11} {:<9} {}",
        "custom", "compatible", "Any OpenAI- or Anthropic-compatible endpoint"
    ));
    items
}

/// Configure and save a built-in preset non-interactively from CLI flags/env.
pub fn setup_preset_non_interactive(
    config: &mut Config,
    path: &Path,
    provider: &str,
    api_key: Option<&str>,
    model: Option<&str>,
) -> Result<String, String> {
    let preset = presets::find(provider).ok_or_else(|| {
        format!("unknown preset '{provider}'; run --list-providers to see presets")
    })?;

    let existing_key = config
        .providers
        .get(preset.id)
        .and_then(|p| p.api_key.as_deref())
        .filter(|k| !k.trim().is_empty())
        .map(str::to_string);

    let key = if preset.auth == Auth::None {
        String::new()
    } else if let Some(raw) = api_key.filter(|k| !k.trim().is_empty()) {
        raw.trim().to_string()
    } else if let Some(key_ref) = presets::default_key_ref(Some(preset)) {
        key_ref
    } else if let Some(saved) = existing_key {
        saved
    } else if preset.id == "opencode" {
        "public".to_string()
    } else {
        let env_hint = preset.env.first().copied().unwrap_or("API_KEY");
        return Err(format!(
            "missing API key for '{}'; pass --api-key or set {env_hint}",
            preset.id
        ));
    };

    let chosen_model = model
        .filter(|m| !m.trim().is_empty())
        .map(str::to_string)
        .or_else(|| {
            config
                .providers
                .get(preset.id)
                .and_then(|p| p.model.clone())
        })
        .unwrap_or_else(|| preset.default_model.to_string());

    let mut profile = config.providers.get(preset.id).cloned().unwrap_or_default();
    profile.preset = Some(preset.id.to_string());
    profile.base_url = Some(preset.base_url.to_string());
    profile.model = Some(chosen_model.clone());
    profile.api_key = Some(key);
    profile.protocol = None;
    profile.auth = None;
    profile.max_tokens_param = None;

    config.providers.insert(preset.id.to_string(), profile);
    config.active = Some(preset.id.to_string());
    config::save_config(path, config)?;
    Ok(chosen_model)
}

/// Configure and save a custom provider profile non-interactively from CLI flags.
#[allow(clippy::too_many_arguments)]
pub fn setup_custom_non_interactive(
    config: &mut Config,
    path: &Path,
    name: &str,
    base_url: &str,
    protocol: Option<&str>,
    auth: Option<&str>,
    api_key: Option<&str>,
    model: Option<&str>,
) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("provider name cannot be empty".to_string());
    }
    let base_url = base_url.trim();
    if base_url.is_empty() {
        return Err("base URL cannot be empty".to_string());
    }

    let existing = config.providers.get(name);
    let protocol = match protocol {
        Some(raw) => Protocol::parse(raw)
            .ok_or_else(|| format!("invalid protocol '{raw}' (expected openai or anthropic)"))?,
        None => existing
            .and_then(|p| p.protocol.as_deref())
            .and_then(Protocol::parse)
            .unwrap_or(Protocol::OpenAi),
    };

    let explicit_key = api_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string);
    let existing_key = existing
        .and_then(|p| p.api_key.as_deref())
        .filter(|k| !k.trim().is_empty())
        .map(str::to_string);

    let auth = match auth {
        Some(raw) => Auth::parse(raw).ok_or_else(|| {
            format!("invalid auth '{raw}' (expected bearer, api-key, x-api-key, or none)")
        })?,
        None => existing
            .and_then(|p| p.auth.as_deref())
            .and_then(Auth::parse)
            .unwrap_or_else(|| {
                if explicit_key.is_none()
                    && existing_key.is_none()
                    && crate::router::is_local_url(base_url)
                {
                    Auth::None
                } else {
                    Auth::Bearer
                }
            }),
    };

    let key = if auth == Auth::None {
        String::new()
    } else if let Some(raw) = explicit_key {
        raw
    } else if let Some(saved) = existing_key {
        saved
    } else {
        return Err(format!(
            "missing API key for '{name}'; pass --api-key or --auth none"
        ));
    };

    let chosen_model = model
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or_else(|| existing.and_then(|p| p.model.clone()))
        .ok_or_else(|| format!("missing model for '{name}'; pass --model MODEL"))?;

    let mut profile = existing.cloned().unwrap_or_default();
    profile.preset = None;
    profile.protocol = Some(protocol.as_str().to_string());
    profile.base_url = Some(base_url.to_string());
    profile.auth = Some(auth.as_str().to_string());
    profile.api_key = Some(key);
    profile.model = Some(chosen_model.clone());
    profile.max_tokens_param = None;

    config.providers.insert(name.to_string(), profile);
    config.active = Some(name.to_string());
    config::save_config(path, config)?;
    Ok(chosen_model)
}

fn discover_models(
    base_url: &str,
    auth: Auth,
    raw_key: &str,
    headers: &[(String, String)],
) -> Option<Vec<ModelInfo>> {
    let api_key = config::resolve_secret(raw_key);
    if auth != Auth::None && api_key.is_empty() {
        ui::warn("No API key available; skipping model discovery.");
        return None;
    }
    match ui::busy(ui::AnimKind::Fetch, "fetching models", || {
        crate::router::fetch_models(base_url, auth, &api_key, headers, Duration::from_secs(30))
    }) {
        Ok(models) => {
            let priced = models
                .iter()
                .filter(|model| model.pricing.is_some())
                .count();
            if priced > 0 {
                println!(
                    "{}Loaded {} models from provider ({} with pricing).{}",
                    ui::green(),
                    models.len(),
                    priced,
                    ui::reset()
                );
            } else {
                println!(
                    "{}Loaded {} models from provider.{}",
                    ui::green(),
                    models.len(),
                    ui::reset()
                );
            }
            Some(models)
        }
        Err(err) => {
            ui::warn(&format!("Could not load provider models: {err}"));
            None
        }
    }
}

fn ask_model(default: Option<&str>, models: Option<&[ModelInfo]>) -> Option<String> {
    let Some(models) = models.filter(|models| !models.is_empty()) else {
        return ask("Model", default);
    };
    let suggested_index = default
        .and_then(|model| models.iter().position(|candidate| candidate.id == model))
        .unwrap_or(0);
    if ui::can_select() {
        return ui::select_model("Choose a model", models, suggested_index)
            .map(|index| models[index].id.clone());
    }
    let suggested = models.get(suggested_index).map(|model| model.id.as_str());
    println!("\n{}Available models{}", ui::bold(), ui::reset());
    for (index, model) in models.iter().enumerate() {
        let marker = if Some(model.id.as_str()) == suggested {
            "*"
        } else {
            " "
        };
        println!("  {:2}. {} {}", index + 1, marker, model.display_label());
    }
    let choice = ask("Model number or ID", suggested)?;
    if let Ok(number) = choice.parse::<usize>() {
        if let Some(model) = number.checked_sub(1).and_then(|index| models.get(index)) {
            return Some(model.id.clone());
        }
        ui::warn("Invalid model number; keeping the suggested model.");
        return suggested.map(str::to_string);
    }
    Some(choice)
}

fn test_profile(config: &Config, name: &str) {
    let settings = match config::build_settings(name, config, &config::Overrides::default()) {
        Ok(settings) => settings,
        Err(err) => {
            ui::error(&err);
            return;
        }
    };
    let router = Router::new(vec![settings]);
    crate::test_connection(&router);
}

pub fn ask(prompt: &str, default: Option<&str>) -> Option<String> {
    let suffix = default
        .map(|value| format!(" [{value}]"))
        .unwrap_or_default();
    print!("{}{}{}{}: ", ui::bold(), prompt, ui::reset(), suffix);
    io::stdout().flush().ok()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line).ok()? == 0 {
        return None;
    }
    let value = line.trim().to_string();
    if value.is_empty() {
        default.map(str::to_string)
    } else {
        Some(value)
    }
}

fn ask_secret(prompt: &str, default: Option<&str>) -> Option<String> {
    let suffix = default
        .map(|value| format!(" [{value}]"))
        .unwrap_or_default();
    let full = format!("{}{}{}{}: ", ui::bold(), prompt, ui::reset(), suffix);
    let raw = if io::stdin().is_terminal() {
        rpassword::prompt_password(&full).ok()?
    } else {
        print!("{full}");
        io::stdout().flush().ok()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line).ok()? == 0 {
            return None;
        }
        line
    };
    let value = raw.trim().to_string();
    if value.is_empty() {
        Some(default.unwrap_or("").to_string())
    } else {
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_interactive_setup_saves_preset_with_explicit_key_and_model() {
        let dir = std::env::temp_dir().join(format!("smolkoda-setup-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.json");
        let mut config = Config::default();

        let model = setup_preset_non_interactive(
            &mut config,
            &path,
            "opencode",
            Some("env:OPENCODE_API_KEY"),
            Some("mimo-v2.6-flash-free"),
        )
        .expect("opencode setup should succeed");

        assert_eq!(model, "mimo-v2.6-flash-free");
        assert_eq!(config.active.as_deref(), Some("opencode"));
        let saved = config.providers.get("opencode").expect("profile saved");
        assert_eq!(saved.preset.as_deref(), Some("opencode"));
        assert_eq!(saved.api_key.as_deref(), Some("env:OPENCODE_API_KEY"));
        assert_eq!(saved.model.as_deref(), Some("mimo-v2.6-flash-free"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_interactive_setup_errors_without_key_for_hosted_preset() {
        let path = std::env::temp_dir().join("smolkoda-unused-config.json");
        let mut config = Config::default();
        let err = setup_preset_non_interactive(&mut config, &path, "openrouter", None, None)
            .expect_err("should fail if no key or env var");
        assert!(err.contains("openrouter") || err.contains("OPENROUTER_API_KEY"));
    }

    #[test]
    fn non_interactive_custom_setup_saves_profile() {
        let dir =
            std::env::temp_dir().join(format!("smolkoda-custom-setup-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.json");
        let mut config = Config::default();

        let model = setup_custom_non_interactive(
            &mut config,
            &path,
            "my-anthropic",
            "https://proxy.example.com",
            Some("anthropic"),
            Some("x-api-key"),
            Some("env:MY_PROXY_KEY"),
            Some("claude-sonnet-4-5"),
        )
        .expect("custom setup should succeed");

        assert_eq!(model, "claude-sonnet-4-5");
        assert_eq!(config.active.as_deref(), Some("my-anthropic"));
        let saved = config.providers.get("my-anthropic").expect("profile saved");
        assert_eq!(saved.preset, None);
        assert_eq!(saved.protocol.as_deref(), Some("anthropic"));
        assert_eq!(saved.base_url.as_deref(), Some("https://proxy.example.com"));
        assert_eq!(saved.auth.as_deref(), Some("x-api-key"));
        assert_eq!(saved.api_key.as_deref(), Some("env:MY_PROXY_KEY"));
        assert_eq!(saved.model.as_deref(), Some("claude-sonnet-4-5"));

        // Local URL defaults to auth=none when no key or auth flag is passed.
        let local_model = setup_custom_non_interactive(
            &mut config,
            &path,
            "local-llm",
            "http://localhost:11434/v1",
            None,
            None,
            None,
            Some("qwen2.5-coder"),
        )
        .expect("local custom setup should default to auth=none");
        assert_eq!(local_model, "qwen2.5-coder");
        let local = config.providers.get("local-llm").expect("local saved");
        assert_eq!(local.protocol.as_deref(), Some("openai"));
        assert_eq!(local.auth.as_deref(), Some("none"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
