use crate::data::AugmentTable;
use std::collections::HashSet;
use unicode_normalization::UnicodeNormalization;

const MAX_EXTRA_NORMALIZED_CHARS: usize = 8;

const BLACKLIST: &[&str] = &[
    "攻击", "防御", "生命", "法术", "魔法", "伤害", "护甲", "技能", "冷却", "移速", "暴击", "吸血",
    "穿透", "功能", "能力", "效果", "被动", "主动", "额外", "持续", "提供", "增加", "获得", "造成",
];

fn alias_for(name: &str) -> Option<&'static str> {
    match name {
        "一板一眼" => Some("板一眼"),
        _ => None,
    }
}

fn is_punctuation(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\''
                | '“'
                | '”'
                | '‘'
                | '’'
                | '`'
                | '.'
                | ','
                | '，'
                | '。'
                | ':'
                | '：'
                | ';'
                | '；'
                | '!'
                | '！'
                | '?'
                | '？'
                | '、'
                | '|'
                | '｜'
                | '/'
                | '\\'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | '《'
                | '》'
                | '【'
                | '】'
                | '「'
                | '」'
                | '『'
                | '』'
                | '-'
                | '_'
                | '='
                | '+'
                | '~'
                | '·'
                | '•'
        )
}

pub fn normalize(value: &str) -> String {
    value.nfkc().filter(|ch| !is_punctuation(*ch)).collect()
}

pub fn is_likely_title_slot_text(raw_text: &str, name: &str) -> bool {
    let normalized_text = normalize(raw_text);
    let normalized_name = normalize(name);
    if normalized_text.is_empty() || normalized_name.is_empty() {
        return false;
    }
    normalized_text.chars().count() <= normalized_name.chars().count() + MAX_EXTRA_NORMALIZED_CHARS
}

fn version_priority(id: u32) -> u32 {
    if id >= 1000 { id + 100_000 } else { id }
}

#[derive(Debug, Clone)]
struct Entry {
    augment_index: usize,
    normalized_name: String,
    normalized_len: usize,
    priority: u32,
}

fn build_entries(table: &AugmentTable) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::with_capacity(table.len());
    let mut seen_names: HashSet<String> = HashSet::new();
    for (index, augment) in table.augments.iter().enumerate() {
        let normalized = normalize(&augment.name);
        if normalized.is_empty() {
            continue;
        }
        if BLACKLIST.contains(&augment.name.as_str()) || BLACKLIST.contains(&normalized.as_str()) {
            continue;
        }
        if !seen_names.insert(normalized.clone()) {
            continue;
        }
        entries.push(Entry {
            augment_index: index,
            normalized_len: normalized.chars().count(),
            normalized_name: normalized,
            priority: version_priority(augment.id),
        });
    }
    entries.sort_by(|a, b| {
        b.normalized_len
            .cmp(&a.normalized_len)
            .then_with(|| b.priority.cmp(&a.priority))
    });
    entries
}

#[derive(Debug, Clone, Copy)]
struct FuzzyMatch {
    start: usize,
    distance: usize,
    match_len: usize,
}

fn fuzzy_find(text: &str, name: &str) -> Option<FuzzyMatch> {
    let text_chars: Vec<char> = text.chars().collect();
    let name_chars: Vec<char> = name.chars().collect();
    let name_len = name_chars.len();
    let text_len = text_chars.len();

    if name_len == 0 || text_len < name_len {
        return None;
    }

    if let Some(byte_index) = text.find(name) {
        let start = text[..byte_index].chars().count();
        return Some(FuzzyMatch {
            start,
            distance: 0,
            match_len: name_len,
        });
    }

    if let Some(alias) = alias_for(name) {
        let normalized_alias = normalize(alias);
        if let Some(byte_index) = text.find(&normalized_alias) {
            let start = text[..byte_index].chars().count();
            return Some(FuzzyMatch {
                start,
                distance: 0,
                match_len: normalized_alias.chars().count(),
            });
        }
    }

    if name_len <= 2 {
        return None;
    }

    let max_distance = if name_len == 3 { 1 } else { name_len / 3 };
    let mut best: Option<FuzzyMatch> = None;
    for start in 0..=text_len - name_len {
        let window: String = text_chars[start..start + name_len].iter().collect();
        let distance = strsim::levenshtein(&window, name);
        if distance <= max_distance
            && best
                .map(|current| distance < current.distance)
                .unwrap_or(true)
        {
            best = Some(FuzzyMatch {
                start,
                distance,
                match_len: name_len,
            });
        }
    }
    best
}

#[derive(Debug, Clone)]
pub struct AugmentMatch {
    pub augment_index: usize,
    /// Best edit distance across all augment names for this slot text.
    pub distance: usize,
}

struct Candidate {
    augment_index: usize,
    start: usize,
    end: usize,
    distance: usize,
    match_len: usize,
    priority: u32,
}

/// Port of matchAugmentTitleRecords: returns up to three non-overlapping matches.
pub fn match_text(text: &str, table: &AugmentTable) -> Vec<AugmentMatch> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let normalized = normalize(text);
    if normalized.is_empty() {
        return Vec::new();
    }

    let entries = build_entries(table);
    let mut candidates: Vec<Candidate> = Vec::new();
    for entry in &entries {
        let Some(found) = fuzzy_find(&normalized, &entry.normalized_name) else {
            continue;
        };
        candidates.push(Candidate {
            augment_index: entry.augment_index,
            start: found.start,
            end: found.start + found.match_len,
            distance: found.distance,
            match_len: found.match_len,
            priority: entry.priority,
        });
    }

    // Two-character names are normally exact-only to avoid false positives.
    // If the OCR text is exactly two characters and only one two-character
    // augment is one edit away, accept it (e.g. 夜将 -> 夜狩). Ambiguous
    // candidates are still rejected.
    if normalized.chars().count() == 2 {
        let near_misses: Vec<&Entry> = entries
            .iter()
            .filter(|entry| {
                entry.normalized_len == 2
                    && strsim::levenshtein(&normalized, &entry.normalized_name) == 1
            })
            .collect();
        if near_misses.len() == 1 {
            let entry = near_misses[0];
            candidates.push(Candidate {
                augment_index: entry.augment_index,
                start: 0,
                end: 2,
                distance: 1,
                match_len: 2,
                priority: entry.priority,
            });
        }
    }

    candidates.sort_by(|a, b| {
        a.distance
            .cmp(&b.distance)
            .then_with(|| b.match_len.cmp(&a.match_len))
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| a.start.cmp(&b.start))
    });

    let mut selected: Vec<Candidate> = Vec::new();
    for candidate in candidates {
        let overlaps = selected
            .iter()
            .any(|kept| candidate.start < kept.end && kept.start < candidate.end);
        if !overlaps {
            selected.push(candidate);
        }
    }
    selected.sort_by_key(|candidate| candidate.start);
    selected
        .into_iter()
        .take(3)
        .map(|candidate| AugmentMatch {
            augment_index: candidate.augment_index,
            distance: candidate.distance,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Augment, AugmentTable};

    fn table(names: &[(u32, &str)]) -> AugmentTable {
        AugmentTable::from_augments(
            names
                .iter()
                .map(|(id, name)| Augment {
                    id: *id,
                    name: (*name).to_string(),
                    rarity: 1,
                    rarity_name: "gold".into(),
                    icon_url: None,
                    key: None,
                    description: None,
                    stats: None,
                })
                .collect(),
        )
    }

    #[test]
    fn normalizes_punctuation_and_spaces() {
        assert_eq!(normalize(" 裁决使 "), "裁决使");
        assert_eq!(normalize("裁决·使"), "裁决使");
        assert_eq!(normalize("「裁决使》"), "裁决使");
    }

    #[test]
    fn matches_exact_name() {
        let table = table(&[(1032, "裁决使")]);
        let found = match_text("裁决使", &table);
        assert_eq!(found.len(), 1);
        assert_eq!(table.get(found[0].augment_index).id, 1032);
        assert_eq!(found[0].distance, 0);
    }

    #[test]
    fn matches_one_wrong_character_in_three_char_name() {
        let table = table(&[(1032, "裁决使")]);
        let found = match_text("批决使", &table);
        assert_eq!(found.len(), 1);
        assert_eq!(table.get(found[0].augment_index).id, 1032);
        assert_eq!(found[0].distance, 1);
    }

    #[test]
    fn does_not_fuzzy_match_ambiguous_two_character_names() {
        let table = table(&[(1, "夜狩"), (2, "夜莺")]);
        assert!(match_text("夜将", &table).is_empty());
    }

    #[test]
    fn matches_unique_one_character_error_in_two_character_name() {
        let table = table(&[(1326, "夜狩")]);
        let found = match_text("夜将", &table);
        assert_eq!(found.len(), 1);
        assert_eq!(table.get(found[0].augment_index).id, 1326);
        assert_eq!(found[0].distance, 1);
    }

    #[test]
    fn skips_blacklisted_words() {
        let table = table(&[(1, "攻击")]);
        assert!(match_text("攻击", &table).is_empty());
    }

    #[test]
    fn keeps_slot_text_length_guard() {
        assert!(is_likely_title_slot_text("裁决使", "裁决使"));
        assert!(!is_likely_title_slot_text(
            "裁决使这是一段明显更长的描述文本",
            "裁决使"
        ));
    }
}
