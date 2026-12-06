use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sysinfo::System;

const CREDENTIAL_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct LcuAuth {
    pub port: u16,
    pub token: String,
}

pub struct LcuClient {
    http: reqwest::blocking::Client,
    auth: Option<LcuAuth>,
    auth_loaded_at: Option<Instant>,
    discovery_retry_after: Option<Instant>,
}

impl LcuClient {
    pub fn new() -> Result<Self> {
        let http = reqwest::blocking::Client::builder()
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(3))
            .build()
            .context("failed to build LCU HTTP client")?;
        Ok(Self {
            http,
            auth: None,
            auth_loaded_at: None,
            discovery_retry_after: None,
        })
    }

    pub fn phase(&mut self) -> Result<String> {
        self.ensure_auth()?;
        let (url, token) = self.endpoint("/lol-gameflow/v1/gameflow-phase");
        let response = self
            .http
            .get(url)
            .basic_auth("riot", Some(token))
            .send()
            .context("LCU gameflow request failed")?;
        if !response.status().is_success() {
            // Credentials may have rotated; force rediscovery on the next call.
            self.auth = None;
            return Err(anyhow!("LCU gameflow returned {}", response.status()));
        }
        let text = response.text().context("failed to read LCU response")?;
        Ok(text.trim().trim_matches('"').to_string())
    }

    /// Accepts the current ready check. The endpoint only exists while the
    /// client is in the `ReadyCheck` phase, so callers should gate on that.
    pub fn accept_ready_check(&mut self) -> Result<()> {
        self.ensure_auth()?;
        let (url, token) = self.endpoint("/lol-matchmaking/v1/ready-check/accept");
        let response = self
            .http
            .post(url)
            .basic_auth("riot", Some(token))
            .send()
            .context("LCU ready-check accept request failed")?;
        let status = response.status();
        if !status.is_success() {
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                self.auth = None;
            }
            return Err(anyhow!("LCU ready-check accept returned {status}"));
        }
        Ok(())
    }

    fn endpoint(&self, path: &str) -> (String, String) {
        let auth = self.auth.as_ref().expect("auth was just loaded");
        (
            format!("https://127.0.0.1:{}{path}", auth.port),
            auth.token.clone(),
        )
    }

    fn ensure_auth(&mut self) -> Result<()> {
        let stale = self
            .auth_loaded_at
            .map(|loaded| loaded.elapsed() >= CREDENTIAL_TTL)
            .unwrap_or(true);
        if self.auth.is_some() && !stale {
            return Ok(());
        }
        if let Some(retry_after) = self.discovery_retry_after
            && Instant::now() < retry_after
        {
            return Err(anyhow!("waiting to retry LCU discovery"));
        }
        match discover_auth() {
            Ok(auth) => {
                self.auth = Some(auth);
                self.auth_loaded_at = Some(Instant::now());
                self.discovery_retry_after = None;
                Ok(())
            }
            Err(error) => {
                self.discovery_retry_after = Some(Instant::now() + Duration::from_secs(3));
                Err(error)
            }
        }
    }
}

pub fn discover_auth() -> Result<LcuAuth> {
    let mut system = System::new_all().context("failed to enumerate system processes")?;
    system.refresh_processes(sysinfo::ProcessesToUpdate::All, true);

    let mut roots: Vec<PathBuf> = Vec::new();
    let mut saw_league_process = false;

    for process in system.processes().values() {
        let name = process.name().to_string_lossy().to_ascii_lowercase();
        let stem = name.strip_suffix(".exe").unwrap_or(&name);
        if stem != "leagueclientux" && stem != "leagueclient" {
            continue;
        }
        saw_league_process = true;
        if let Some(exe) = process.exe()
            && let Some(parent) = exe.parent()
        {
            roots.push(parent.to_path_buf());
            if let Some(grandparent) = parent.parent() {
                roots.push(grandparent.to_path_buf());
            }
        }
        let args: Vec<String> = process
            .cmd()
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let port = find_arg(&args, "--app-port=");
        let token = find_arg(&args, "--remoting-auth-token=");
        if let (Some(port), Some(token)) = (port, token)
            && let Ok(port) = port.parse::<u16>()
        {
            return Ok(LcuAuth { port, token });
        }
    }

    if let Ok(configured) = std::env::var("ARAMGG_LOL_PATH") {
        roots.push(PathBuf::from(configured));
    }
    roots.extend(riot_install_roots());
    roots.extend(common_install_dirs());
    let roots = dedupe_roots(roots);

    if let Some(auth) = auth_from_lockfiles(&roots) {
        return Ok(auth);
    }
    if let Some(auth) = auth_from_logs(&roots) {
        return Ok(auth);
    }

    if saw_league_process {
        Err(anyhow!(
            "League process found, but no lockfile/log credentials were readable"
        ))
    } else {
        Err(anyhow!(
            "could not discover LCU credentials (is the League client running?)"
        ))
    }
}

/// One-shot probe that bypasses the discovery cache (used by the `lcu` CLI command).
pub fn probe_phase(auth: &LcuAuth) -> Result<String> {
    let http = reqwest::blocking::Client::builder()
        .danger_accept_invalid_certs(true)
        .timeout(Duration::from_secs(3))
        .build()
        .context("failed to build LCU HTTP client")?;
    let url = format!(
        "https://127.0.0.1:{}/lol-gameflow/v1/gameflow-phase",
        auth.port
    );
    let response = http
        .get(url)
        .basic_auth("riot", Some(auth.token.clone()))
        .send()
        .context("LCU gameflow request failed")?;
    if !response.status().is_success() {
        return Err(anyhow!("LCU gameflow returned {}", response.status()));
    }
    let text = response.text().context("failed to read LCU response")?;
    Ok(text.trim().trim_matches('"').to_string())
}

fn find_arg(args: &[String], prefix: &str) -> Option<String> {
    args.iter()
        .find_map(|arg| arg.strip_prefix(prefix).map(str::to_string))
}

fn auth_from_lockfiles(roots: &[PathBuf]) -> Option<LcuAuth> {
    for root in roots {
        for candidate in [
            root.join("lockfile"),
            root.join("LeagueClient").join("lockfile"),
            root.join("Game").join("lockfile"),
            root.join("..").join("lockfile"),
        ] {
            if let Ok(auth) = read_lockfile(&candidate) {
                return Some(auth);
            }
        }
    }
    None
}

fn read_lockfile(path: &Path) -> Result<LcuAuth> {
    let content =
        fs::read_to_string(path).with_context(|| format!("failed to read {}", path.display()))?;
    let parts: Vec<&str> = content.trim().split(':').collect();
    if parts.len() < 4 {
        return Err(anyhow!("invalid lockfile format at {}", path.display()));
    }
    Ok(LcuAuth {
        port: parts[2].parse().context("invalid LCU port in lockfile")?,
        token: parts[3].to_string(),
    })
}

fn auth_from_logs(roots: &[PathBuf]) -> Option<LcuAuth> {
    for root in roots {
        for dir in [
            root.join("LeagueClient"),
            root.join("Logs").join("LeagueClient Logs"),
            root.join("Game").join("Logs").join("LeagueClient Logs"),
        ] {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            let mut log_files: Vec<(std::time::SystemTime, PathBuf)> = entries
                .filter_map(|entry| {
                    let entry = entry.ok()?;
                    let file_name = entry.file_name().to_string_lossy().to_string();
                    if !file_name.contains("LeagueClientUx.log") || file_name.contains("-tracing") {
                        return None;
                    }
                    let modified = entry.metadata().ok()?.modified().ok()?;
                    Some((modified, entry.path()))
                })
                .collect();
            log_files.sort_by_key(|entry| std::cmp::Reverse(entry.0));
            for (_, file) in log_files.into_iter().take(3) {
                if let Some(auth) = parse_auth_from_log(&file) {
                    return Some(auth);
                }
            }
        }
    }
    None
}

fn parse_auth_from_log(path: &Path) -> Option<LcuAuth> {
    let mut file = fs::File::open(path).ok()?;
    let mut buffer = vec![0_u8; 512 * 1024];
    let read = file.read(&mut buffer).ok()?;
    let content = String::from_utf8_lossy(&buffer[..read]);

    let port = extract_log_arg(&content, "--app-port=")?;
    let token = extract_log_arg(&content, "--remoting-auth-token=")?;
    Some(LcuAuth {
        port: port.parse().ok()?,
        token,
    })
}

fn extract_log_arg(content: &str, prefix: &str) -> Option<String> {
    let start = content.find(prefix)? + prefix.len();
    let rest = &content[start..];
    let end = rest
        .find(|ch: char| ch.is_whitespace() || ch == '"' || ch == '\'')
        .unwrap_or(rest.len());
    let value = &rest[..end];
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn riot_install_roots() -> Vec<PathBuf> {
    let program_data = std::env::var("PROGRAMDATA").unwrap_or_else(|_| "C:\\ProgramData".into());
    let manifest_path = Path::new(&program_data)
        .join("Riot Games")
        .join("RiotClientInstalls.json");
    let Ok(text) = fs::read_to_string(&manifest_path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };

    let mut raw_paths = Vec::new();
    collect_manifest_paths(&value, &mut raw_paths);

    let mut roots = Vec::new();
    for raw in raw_paths {
        let Some(path) = normalize_windows_path(&raw) else {
            continue;
        };
        let lower = path.to_string_lossy().to_ascii_lowercase();
        if lower.ends_with(".exe") {
            if let Some(dir) = path.parent() {
                roots.push(dir.to_path_buf());
                if let Some(parent) = dir.parent() {
                    roots.push(parent.to_path_buf());
                }
            }
        } else if path.is_dir() {
            roots.push(path.clone());
            if let Some(parent) = path.parent() {
                roots.push(parent.to_path_buf());
            }
        }
    }
    roots.into_iter().filter(|root| root.is_dir()).collect()
}

fn collect_manifest_paths(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => {
            for item in items {
                collect_manifest_paths(item, out);
            }
        }
        Value::Object(map) => {
            for (key, child) in map {
                out.push(key.clone());
                collect_manifest_paths(child, out);
            }
        }
        _ => {}
    }
}

fn normalize_windows_path(raw: &str) -> Option<PathBuf> {
    let replaced = raw.replace('/', "\\");
    let mut prefix = String::new();
    let mut parts: Vec<String> = Vec::new();
    for (index, part) in replaced.split('\\').enumerate() {
        if index == 0 && part.len() == 2 && part.ends_with(':') {
            prefix = format!("{part}\\");
            continue;
        }
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part.to_string()),
        }
    }
    if prefix.is_empty() {
        return None;
    }
    Some(PathBuf::from(format!("{prefix}{}", parts.join("\\"))))
}

fn dedupe_roots(roots: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut deduped = Vec::new();
    for root in roots {
        let key = root.to_string_lossy().to_ascii_lowercase();
        if seen.insert(key) {
            deduped.push(root);
        }
    }
    deduped
}

fn common_install_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for drive in ['C', 'D', 'E', 'F'] {
        dirs.push(PathBuf::from(format!(
            "{drive}:\\Riot Games\\League of Legends"
        )));
        dirs.push(PathBuf::from(format!(
            "{drive}:\\Program Files\\Riot Games\\League of Legends"
        )));
        dirs.push(PathBuf::from(format!(
            "{drive}:\\Program Files (x86)\\Riot Games\\League of Legends"
        )));
        dirs.push(PathBuf::from(format!("{drive}:\\WeGameApps\\英雄联盟")));
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_forward_slashes_and_parent_segments() {
        let path = normalize_windows_path(
            "c:/wegameapps/英雄联盟（含经典模式）/riot client/../LeagueClient/",
        )
        .unwrap();
        assert_eq!(
            path.to_string_lossy().to_ascii_lowercase(),
            "c:\\wegameapps\\英雄联盟（含经典模式）\\leagueclient"
        );
    }

    #[test]
    fn extracts_auth_arguments_from_log_lines() {
        let line = "Cef CommandLine: LeagueClientUx.exe --app-pid=8040 --app-port=60895 --remoting-auth-token=abc_DEF-123 --region=TENCENT";
        assert_eq!(
            extract_log_arg(line, "--app-port=").as_deref(),
            Some("60895")
        );
        assert_eq!(
            extract_log_arg(line, "--remoting-auth-token=").as_deref(),
            Some("abc_DEF-123")
        );
    }
}
