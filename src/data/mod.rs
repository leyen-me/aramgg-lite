use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

const DEFAULT_DATA_ORIGIN: &str = "https://data.dtodo.cn";
const DATA_API_PREFIX: &str = "/api/client/v1";

pub fn data_origin() -> String {
    std::env::var("ARAMGG_DATA_API_ORIGIN")
        .unwrap_or_else(|_| DEFAULT_DATA_ORIGIN.to_string())
        .trim_end_matches('/')
        .to_string()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AugmentStats {
    #[serde(default)]
    pub tier: Option<u32>,
    #[serde(default)]
    pub win_rate: Option<f64>,
    #[serde(default)]
    pub pick_rate: Option<f64>,
    #[serde(default)]
    pub games: Option<u64>,
    #[serde(default)]
    pub wins: Option<u64>,
    #[serde(default)]
    pub rank: Option<u32>,
    #[serde(default)]
    pub total: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Augment {
    pub id: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub rarity: u32,
    #[serde(default)]
    pub rarity_name: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub stats: Option<AugmentStats>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AugmentFile {
    data: Vec<Augment>,
    #[serde(default)]
    data_version: Option<String>,
    #[serde(default)]
    game_patch: Option<String>,
    #[serde(default)]
    locale: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AugmentTable {
    pub augments: Vec<Augment>,
    pub data_version: Option<String>,
    pub game_patch: Option<String>,
    pub locale: Option<String>,
}

impl AugmentTable {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let text = std::fs::read_to_string(path.as_ref())
            .with_context(|| format!("failed to read {}", path.as_ref().display()))?;
        Self::from_json_text(&text)
    }

    pub fn from_json_text(text: &str) -> Result<Self> {
        let file: AugmentFile =
            serde_json::from_str(text).context("failed to parse augment data JSON")?;
        Ok(Self {
            augments: file.data,
            data_version: file.data_version,
            game_patch: file.game_patch,
            locale: file.locale,
        })
    }

    pub fn from_augments(augments: Vec<Augment>) -> Self {
        Self {
            augments,
            data_version: None,
            game_patch: None,
            locale: None,
        }
    }

    pub fn get(&self, index: usize) -> &Augment {
        &self.augments[index]
    }

    pub fn len(&self) -> usize {
        self.augments.len()
    }
}

/// Writable location for downloaded client data. The install directory may be
/// read-only, so keep mutable cache files under the user's local app data.
pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return PathBuf::from(local).join("aramgg-lite");
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg).join("aramgg-lite");
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home).join(".local/share/aramgg-lite");
        }
    }
    std::env::temp_dir().join("aramgg-lite")
}

/// Load the newest complete cached version, falling back to the bundled file.
pub fn load_best(resources_dir: &Path, data_dir: &Path) -> Result<AugmentTable> {
    let bundled = AugmentTable::load(resources_dir.join("augments.json"))?;
    let versions_dir = data_dir.join("versions");
    let mut candidates: Vec<(Vec<u64>, PathBuf)> = Vec::new();
    if let Ok(entries) = fs::read_dir(&versions_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let file = path.join("augments.json");
            if !file.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            candidates.push((version_key(&name), file));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));

    for (_, file) in candidates {
        let Ok(cached) = AugmentTable::load(&file) else {
            continue;
        };
        let Some(cached_version) = cached.data_version.as_deref() else {
            continue;
        };
        if version_is_newer(cached_version, bundled.data_version.as_deref()) {
            return Ok(cached);
        }
    }
    Ok(bundled)
}

/// Check the public client-data API in the background and activate a newer
/// augments.json when one is available.
pub fn spawn_updater(
    sender: Sender<AugmentTable>,
    current_version: Option<String>,
    data_dir: PathBuf,
) {
    std::thread::spawn(move || {
        if std::env::var("ARAMGG_DISABLE_DATA_UPDATE").ok().as_deref() == Some("1") {
            return;
        }
        for attempt in 0..2 {
            match update_once(current_version.as_deref(), &data_dir) {
                Ok(Some(table)) => {
                    let _ = sender.send(table);
                    return;
                }
                Ok(None) => return,
                Err(error) => {
                    crate::logging::write(&format!(
                        "[data] update attempt {} failed: {error:#}",
                        attempt + 1
                    ));
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        }
    });
}

pub fn update_once(current_version: Option<&str>, data_dir: &Path) -> Result<Option<AugmentTable>> {
    if std::env::var("ARAMGG_DISABLE_DATA_UPDATE").ok().as_deref() == Some("1") {
        return Ok(None);
    }

    let origin = data_origin();
    ensure_trusted_origin(&origin)?;

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .context("failed to build data API client")?;

    let config_url = format!("{origin}{DATA_API_PREFIX}/config");
    let config: RemoteConfig = client
        .get(&config_url)
        .header("accept", "application/json")
        .send()
        .context("data config request failed")?
        .error_for_status()
        .context("data config returned an error")?
        .json()
        .context("failed to parse data config")?;

    if let Some(locale) = config.locale.as_deref()
        && locale != "zh-CN"
    {
        crate::logging::write(&format!(
            "[data] remote config locale {locale} is not zh-CN; keeping local data"
        ));
        return Ok(None);
    }

    if !version_is_newer(&config.data_version, current_version) {
        if let Some(version) = current_version
            && let Err(error) = ensure_champion_assets(&client, &origin, version, data_dir)
        {
            crate::logging::write(&format!("[data] champion assets unavailable: {error:#}"));
        }
        crate::logging::write(&format!("[data] up to date ({})", config.data_version));
        return Ok(None);
    }
    crate::logging::write(&format!(
        "[data] remote {} (local {})",
        config.data_version,
        current_version.unwrap_or("none")
    ));

    let manifest_path = config.manifest.clone().unwrap_or_else(|| {
        format!(
            "{DATA_API_PREFIX}/data/{}/manifest.json",
            config.data_version
        )
    });
    let manifest_url = resolve_url(&origin, &manifest_path)?;
    let manifest: RemoteManifest = client
        .get(manifest_url)
        .header("accept", "application/json")
        .send()
        .context("data manifest request failed")?
        .error_for_status()
        .context("data manifest returned an error")?
        .json()
        .context("failed to parse data manifest")?;

    let file = manifest
        .files
        .iter()
        .find(|file| file.path == "augments.json")
        .ok_or_else(|| anyhow!("manifest does not contain augments.json"))?;
    let url = resolve_url(&origin, &file.url)?;
    let bytes = client
        .get(url)
        .send()
        .context("augments.json download failed")?
        .error_for_status()
        .context("augments.json returned an error")?
        .bytes()
        .context("failed to read augments.json body")?;

    if bytes.len() as u64 != file.bytes {
        bail!(
            "augments.json size mismatch: got {} expected {}",
            bytes.len(),
            file.bytes
        );
    }
    let actual_hash = format!("sha256-{:x}", Sha256::digest(&bytes));
    if !file.hash.eq_ignore_ascii_case(&actual_hash) {
        bail!("augments.json hash mismatch");
    }

    let text = std::str::from_utf8(&bytes).context("augments.json is not UTF-8")?;
    let table = AugmentTable::from_json_text(text)?;
    if table.data_version.as_deref() != Some(config.data_version.as_str()) {
        bail!("downloaded augments.json dataVersion does not match config");
    }

    let version_dir = data_dir
        .join("versions")
        .join(safe_version_name(&config.data_version)?);
    fs::create_dir_all(&version_dir)
        .with_context(|| format!("failed to create {}", version_dir.display()))?;
    let target = version_dir.join("augments.json");
    fs::write(&target, &bytes).with_context(|| format!("failed to write {}", target.display()))?;

    if let Err(error) = ensure_champion_assets(&client, &origin, &config.data_version, data_dir) {
        crate::logging::write(&format!("[data] champion assets unavailable: {error:#}"));
    }

    crate::logging::write(&format!(
        "[data] updated to {} (patch {}, {} augments)",
        config.data_version,
        table.game_patch.as_deref().unwrap_or("?"),
        table.len()
    ));
    Ok(Some(table))
}

fn version_key(version: &str) -> Vec<u64> {
    version
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn version_is_newer(remote: &str, local: Option<&str>) -> bool {
    let Some(local) = local else {
        return true;
    };
    version_key(remote) > version_key(local)
}

fn safe_version_name(version: &str) -> Result<String> {
    if version.is_empty()
        || version.contains("..")
        || !version
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
    {
        bail!("unsafe data version: {version}");
    }
    Ok(version.to_string())
}

fn ensure_trusted_origin(origin: &str) -> Result<()> {
    let trusted = origin.starts_with("https://")
        || origin.starts_with("http://127.0.0.1")
        || origin.starts_with("http://localhost");
    if !trusted {
        bail!("data API origin must be HTTPS (or localhost for development)");
    }
    Ok(())
}

fn resolve_url(origin: &str, path: &str) -> Result<String> {
    if path.starts_with("https://") || path.starts_with("http://") {
        let trusted = path.starts_with(origin)
            || path.starts_with("https://data.dtodo.cn")
            || path.starts_with("https://cdn.dtodo.cn");
        if !trusted {
            bail!("untrusted data URL: {path}");
        }
        return Ok(path.to_string());
    }
    if path.starts_with('/') {
        return Ok(format!("{origin}{path}"));
    }
    Ok(format!("{origin}{DATA_API_PREFIX}/{path}"))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoteConfig {
    data_version: String,
    #[serde(default)]
    manifest: Option<String>,
    #[serde(default)]
    locale: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RemoteManifest {
    #[serde(default)]
    files: Vec<RemoteFile>,
}

#[derive(Debug, Deserialize)]
struct RemoteFile {
    path: String,
    url: String,
    bytes: u64,
    hash: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChampionBase {
    pub id: u32,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Deserialize)]
struct ChampionFile {
    data: Vec<ChampionBase>,
}

#[derive(Debug, Clone)]
pub struct ChampionRoster {
    by_alias: HashMap<String, u32>,
    by_name: HashMap<String, u32>,
}

impl ChampionRoster {
    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        Self::from_json_text(&text)
    }

    pub fn from_json_text(text: &str) -> Result<Self> {
        let file: ChampionFile =
            serde_json::from_str(text).context("failed to parse champions.json")?;
        let mut by_alias = HashMap::new();
        let mut by_name = HashMap::new();
        for champion in file.data {
            if !champion.alias.is_empty() {
                by_alias.insert(champion.alias.to_lowercase(), champion.id);
            }
            if !champion.name.is_empty() {
                by_name.insert(champion.name.to_lowercase(), champion.id);
            }
        }
        Ok(Self { by_alias, by_name })
    }

    pub fn find(&self, raw: &str) -> Option<u32> {
        let normalized = raw.trim().to_lowercase();
        if normalized.is_empty() {
            return None;
        }
        let stripped = normalized
            .strip_prefix("game_character_displayname_")
            .unwrap_or(&normalized);
        self.by_alias
            .get(stripped)
            .copied()
            .or_else(|| self.by_name.get(&normalized).copied())
    }
}

pub fn load_champion_roster(data_dir: &Path, version: &str) -> Result<ChampionRoster> {
    let path = data_dir
        .join("versions")
        .join(safe_version_name(version)?)
        .join("champions.json");
    ChampionRoster::load(&path)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChampionShardFile {
    #[serde(default)]
    pub data_version: Option<String>,
    #[serde(default)]
    pub champions: HashMap<String, ChampionDetail>,
}

#[derive(Debug, Deserialize)]
pub struct ChampionDetail {
    #[serde(default)]
    pub augments: Vec<ChampionAugment>,
}

#[derive(Debug, Deserialize)]
pub struct ChampionAugment {
    pub id: u32,
    #[serde(default)]
    pub stats: Option<AugmentStats>,
}

#[derive(Debug, Clone)]
pub struct ChampionShard {
    pub data_version: Option<String>,
    pub champion_id: u32,
    pub augments: HashMap<u32, AugmentStats>,
}

impl ChampionShard {
    pub fn load(path: &Path, champion_id: u32) -> Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        Self::from_json_text(&text, champion_id)
    }

    pub fn from_json_text(text: &str, champion_id: u32) -> Result<Self> {
        let file: ChampionShardFile =
            serde_json::from_str(text).context("failed to parse champion shard")?;
        let detail = file
            .champions
            .get(&champion_id.to_string())
            .ok_or_else(|| anyhow!("champion {champion_id} not present in shard"))?;
        let mut augments = HashMap::new();
        for augment in &detail.augments {
            if let Some(stats) = &augment.stats {
                augments.insert(augment.id, stats.clone());
            }
        }
        Ok(Self {
            data_version: file.data_version,
            champion_id,
            augments,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChampionShardIndex {
    #[serde(default)]
    shards: Vec<ChampionShardEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChampionShardEntry {
    #[serde(default)]
    champion_ids: Vec<u32>,
    #[serde(default)]
    path: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    hash: String,
}

pub fn ensure_champion_assets(
    client: &reqwest::blocking::Client,
    origin: &str,
    version: &str,
    data_dir: &Path,
) -> Result<()> {
    let version_dir = data_dir.join("versions").join(safe_version_name(version)?);
    fs::create_dir_all(&version_dir)?;

    let champions_path = version_dir.join("champions.json");
    if !champions_path.is_file() {
        let url = resolve_url(
            origin,
            &format!("{DATA_API_PREFIX}/data/{version}/champions.json"),
        )?;
        let bytes = client
            .get(url)
            .header("accept", "application/json")
            .send()
            .context("champions.json download failed")?
            .error_for_status()?
            .bytes()?;
        serde_json::from_slice::<serde_json::Value>(&bytes)
            .context("downloaded champions.json is invalid")?;
        fs::write(&champions_path, &bytes)
            .with_context(|| format!("failed to write {}", champions_path.display()))?;
    }

    let shard_dir = version_dir.join("champion-shards");
    fs::create_dir_all(&shard_dir)?;
    let index_path = shard_dir.join("index.json");
    if !index_path.is_file() {
        let url = resolve_url(
            origin,
            &format!("{DATA_API_PREFIX}/data/{version}/champion-shards/index.json"),
        )?;
        let bytes = client
            .get(url)
            .header("accept", "application/json")
            .send()
            .context("champion shard index download failed")?
            .error_for_status()?
            .bytes()?;
        serde_json::from_slice::<ChampionShardIndex>(&bytes)
            .context("downloaded champion shard index is invalid")?;
        fs::write(&index_path, &bytes)
            .with_context(|| format!("failed to write {}", index_path.display()))?;
    }
    Ok(())
}

fn load_shard_index(data_dir: &Path, version: &str) -> Result<ChampionShardIndex> {
    let path = data_dir
        .join("versions")
        .join(safe_version_name(version)?)
        .join("champion-shards")
        .join("index.json");
    let text =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_str(&text).context("failed to parse champion shard index")
}

pub fn ensure_champion_shard(
    client: &reqwest::blocking::Client,
    origin: &str,
    version: &str,
    champion_id: u32,
    data_dir: &Path,
) -> Result<Option<ChampionShard>> {
    ensure_champion_assets(client, origin, version, data_dir)?;
    let index = load_shard_index(data_dir, version)?;
    let Some(entry) = index
        .shards
        .iter()
        .find(|entry| entry.champion_ids.contains(&champion_id))
    else {
        return Ok(None);
    };
    if entry.path.contains("..") || !entry.path.starts_with("champion-shards/") {
        bail!("unsafe champion shard path");
    }
    let version_dir = data_dir.join("versions").join(safe_version_name(version)?);
    let path = version_dir.join(&entry.path);
    if !path.is_file() {
        let url = resolve_url(origin, &entry.url)?;
        let bytes = client
            .get(url)
            .send()
            .context("champion shard download failed")?
            .error_for_status()?
            .bytes()?;
        if bytes.len() as u64 != entry.bytes {
            bail!(
                "champion shard size mismatch: got {} expected {}",
                bytes.len(),
                entry.bytes
            );
        }
        let actual = format!("sha256-{:x}", Sha256::digest(&bytes));
        if !entry.hash.eq_ignore_ascii_case(&actual) {
            bail!("champion shard hash mismatch");
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, &bytes).with_context(|| format!("failed to write {}", path.display()))?;
    }
    Ok(Some(ChampionShard::load(&path, champion_id)?))
}
