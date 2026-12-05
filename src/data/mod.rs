use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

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

#[derive(Deserialize)]
struct AugmentFile {
    data: Vec<Augment>,
}

pub struct AugmentTable {
    pub augments: Vec<Augment>,
}

impl AugmentTable {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let text = std::fs::read_to_string(path.as_ref())
            .with_context(|| format!("failed to read {}", path.as_ref().display()))?;
        let file: AugmentFile = serde_json::from_str(&text)
            .with_context(|| format!("failed to parse {}", path.as_ref().display()))?;
        Ok(Self {
            augments: file.data,
        })
    }

    pub fn from_augments(augments: Vec<Augment>) -> Self {
        Self { augments }
    }

    pub fn get(&self, index: usize) -> &Augment {
        &self.augments[index]
    }

    pub fn len(&self) -> usize {
        self.augments.len()
    }
}
