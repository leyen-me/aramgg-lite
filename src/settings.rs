use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

const AUTO_ACCEPT_ENV: &str = "ARAMGG_AUTO_ACCEPT";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub auto_accept: bool,
}

pub fn path() -> PathBuf {
    crate::data::data_dir().join("settings.json")
}

/// Loads the persisted settings, then applies the optional environment override.
/// The environment value is intentionally not persisted: it only affects this run.
pub fn load() -> Settings {
    let mut settings = load_file();
    if let Some(enabled) = auto_accept_from_env() {
        settings.auto_accept = enabled;
    }
    settings
}

pub fn set_auto_accept(enabled: bool) -> Result<()> {
    let mut settings = load_file();
    settings.auto_accept = enabled;
    save(&settings)
}

fn load_file() -> Settings {
    fs::read_to_string(path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save(settings: &Settings) -> Result<()> {
    let path = path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(settings)?;
    fs::write(&path, text).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

fn auto_accept_from_env() -> Option<bool> {
    std::env::var(AUTO_ACCEPT_ENV)
        .ok()
        .and_then(|raw| parse_bool(&raw))
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" => Some(true),
        "0" | "false" | "off" | "no" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_boolean_values() {
        for value in ["1", "true", "ON", "yes", " true "] {
            assert_eq!(parse_bool(value), Some(true), "value={value:?}");
        }
        for value in ["0", "false", "Off", "no"] {
            assert_eq!(parse_bool(value), Some(false), "value={value:?}");
        }
        assert_eq!(parse_bool("maybe"), None);
    }

    #[test]
    fn settings_round_trip() {
        let settings = Settings { auto_accept: true };
        let text = serde_json::to_string(&settings).unwrap();
        let parsed: Settings = serde_json::from_str(&text).unwrap();
        assert!(parsed.auto_accept);
    }

    #[test]
    fn missing_fields_default_to_disabled() {
        let parsed: Settings = serde_json::from_str("{}").unwrap();
        assert!(!parsed.auto_accept);
    }
}
