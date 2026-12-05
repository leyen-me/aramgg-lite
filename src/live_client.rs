use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct LiveChampion {
    pub champion_id: Option<u32>,
    pub champion_name: Option<String>,
}

/// Read the in-game champion from the local Live Client Data API. This endpoint
/// only exists while a game is running.
pub fn fetch_live_champion() -> Option<LiveChampion> {
    let client = reqwest::blocking::Client::builder()
        .danger_accept_invalid_certs(true)
        .timeout(Duration::from_secs(2))
        .build()
        .ok()?;
    let value: Value = client
        .get("https://127.0.0.1:2999/liveclientdata/allgamedata")
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .ok()?;

    let active = value.get("activePlayer").unwrap_or(&Value::Null);
    let mut champion_id = active
        .get("championId")
        .and_then(as_u32)
        .or_else(|| active.get("championID").and_then(as_u32));
    let mut champion_name = active
        .get("rawChampionName")
        .and_then(as_str)
        .or_else(|| active.get("championName").and_then(as_str))
        .map(str::to_string);

    if champion_id.is_none() {
        let players = value.get("allPlayers").and_then(|value| value.as_array());
        if let Some(players) = players {
            let active_names = identity_candidates(active);
            let matched = players
                .iter()
                .find(|player| {
                    identity_candidates(player)
                        .iter()
                        .any(|name| active_names.contains(name))
                })
                .or_else(|| (players.len() == 1).then(|| &players[0]));
            if let Some(player) = matched {
                champion_id = player
                    .get("championId")
                    .and_then(as_u32)
                    .or_else(|| player.get("championID").and_then(as_u32));
                champion_name = player
                    .get("rawChampionName")
                    .and_then(as_str)
                    .or_else(|| player.get("championName").and_then(as_str))
                    .map(str::to_string);
            }
        }
    }

    Some(LiveChampion {
        champion_id,
        champion_name,
    })
}

fn as_u32(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .map(|number| number as u32)
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

fn as_str(value: &Value) -> Option<&str> {
    value.as_str()
}

fn identity_candidates(value: &Value) -> Vec<String> {
    let mut names = Vec::new();
    for key in ["summonerName", "riotId", "riotIdGameName"] {
        if let Some(name) = value.get(key).and_then(as_str) {
            names.push(name.to_lowercase());
        }
    }
    if let (Some(game_name), Some(tag_line)) = (
        value.get("riotIdGameName").and_then(as_str),
        value.get("riotIdTagLine").and_then(as_str),
    ) {
        names.push(format!("{game_name}#{tag_line}").to_lowercase());
    }
    names
}
