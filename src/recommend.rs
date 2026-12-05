use std::cmp::Ordering;
use std::collections::HashMap;

use crate::analyze::{AnalysisResult, MatchedAugment};
use crate::data::{AugmentStats, AugmentTable, ChampionShard};

#[derive(Debug, Clone)]
struct Record {
    id: u32,
    rank: Option<u32>,
    total: Option<u32>,
    tier: Option<u32>,
    win_rate: Option<f64>,
    pick_rate: Option<f64>,
    games: Option<u64>,
}

fn record_from_stats(id: u32, stats: &AugmentStats) -> Record {
    Record {
        id,
        rank: stats.rank,
        total: stats.total,
        tier: stats.tier,
        win_rate: stats.win_rate,
        pick_rate: stats.pick_rate,
        games: stats.games,
    }
}

fn legacy_score(record: &Record) -> Option<f64> {
    let win_rate = record.win_rate?;
    let pick_rate = record.pick_rate.unwrap_or(0.0);
    let games = record.games.unwrap_or(0) as f64;
    Some(win_rate * 0.6 + pick_rate * 0.2 + (games / 1000.0).min(1.0) * 0.2)
}

fn compare_tier_and_pick_rate(left: &Record, right: &Record) -> Ordering {
    left.tier
        .unwrap_or(u32::MAX)
        .cmp(&right.tier.unwrap_or(u32::MAX))
        .then_with(|| {
            let left_pick = left.pick_rate.unwrap_or(-1.0);
            let right_pick = right.pick_rate.unwrap_or(-1.0);
            right_pick
                .partial_cmp(&left_pick)
                .unwrap_or(Ordering::Equal)
        })
        .then_with(|| left.id.cmp(&right.id))
}

pub fn label_for_score(score: f64) -> &'static str {
    if score >= 0.6 {
        "必选"
    } else if score >= 0.5 {
        "强"
    } else if score >= 0.4 {
        "推荐"
    } else if score >= 0.3 {
        "可选"
    } else {
        "冷门"
    }
}

fn percentile(rank: u32, total: u32) -> f64 {
    if total <= 1 {
        return 1.0;
    }
    ((total as f64 - rank as f64) / (total as f64 - 1.0)).clamp(0.0, 1.0)
}

/// Mirrors `rankAugmentRecommendations` from the original client:
/// authoritative rank -> tier + pick rate -> legacy weighted score.
fn rank_records(records: &[Record]) -> HashMap<u32, (u32, u32, f64)> {
    if records.is_empty() {
        return HashMap::new();
    }

    let authoritative = records.iter().all(|record| record.rank.unwrap_or(0) > 0);
    let tier_priority = !authoritative && records.iter().any(|record| record.tier.is_some());
    let legacy =
        !authoritative && !tier_priority && records.iter().any(|record| record.win_rate.is_some());

    let mut sorted = records.to_vec();
    sorted.sort_by(|left, right| {
        if authoritative {
            return left
                .rank
                .unwrap_or(u32::MAX)
                .cmp(&right.rank.unwrap_or(u32::MAX));
        }
        if tier_priority {
            return compare_tier_and_pick_rate(left, right);
        }
        if legacy {
            let left_score = legacy_score(left).unwrap_or(f64::MIN);
            let right_score = legacy_score(right).unwrap_or(f64::MIN);
            return right_score
                .partial_cmp(&left_score)
                .unwrap_or(Ordering::Equal)
                .then_with(|| compare_tier_and_pick_rate(left, right));
        }
        compare_tier_and_pick_rate(left, right)
    });

    let total_fallback = sorted.len() as u32;
    let mut scored = HashMap::with_capacity(sorted.len());
    for (index, record) in sorted.iter().enumerate() {
        let (rank, total) = if authoritative {
            (
                record.rank.unwrap_or(index as u32 + 1),
                record.total.unwrap_or(total_fallback),
            )
        } else {
            (index as u32 + 1, total_fallback)
        };
        let score = if authoritative || tier_priority {
            percentile(rank, total)
        } else {
            legacy_score(record).unwrap_or_else(|| percentile(rank, total))
        };
        scored.insert(record.id, (rank, total, score));
    }
    scored
}

fn global_scores(table: &AugmentTable) -> HashMap<u32, (u32, u32, f64)> {
    let records: Vec<Record> = table
        .augments
        .iter()
        .filter_map(|augment| {
            augment
                .stats
                .as_ref()
                .map(|stats| record_from_stats(augment.id, stats))
        })
        .collect();
    rank_records(&records)
}

fn apply_score(augment: &mut MatchedAugment, score: (u32, u32, f64)) {
    augment.rank = Some(score.0);
    augment.total = Some(score.1);
    augment.recommend_score = Some(score.2);
}

pub fn apply_global(result: &mut AnalysisResult, table: &AugmentTable) {
    let scores = global_scores(table);
    for augment in &mut result.augments {
        if let Some(score) = scores.get(&augment.id).copied() {
            apply_score(augment, score);
        }
    }
}

pub fn apply_champion(result: &mut AnalysisResult, shard: &ChampionShard, table: &AugmentTable) {
    let champion_records: Vec<Record> = shard
        .augments
        .iter()
        .map(|(id, stats)| record_from_stats(*id, stats))
        .collect();
    let champion_scores = rank_records(&champion_records);
    let mut needs_global = false;

    for augment in &mut result.augments {
        if let Some(score) = champion_scores.get(&augment.id).copied() {
            apply_score(augment, score);
        } else {
            needs_global = true;
        }
    }

    if needs_global {
        let global = global_scores(table);
        for augment in &mut result.augments {
            if augment.recommend_score.is_none()
                && let Some(score) = global.get(&augment.id).copied()
            {
                apply_score(augment, score);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(
        id: u32,
        rank: Option<u32>,
        total: Option<u32>,
        tier: Option<u32>,
        win: Option<f64>,
        pick: Option<f64>,
        games: Option<u64>,
    ) -> Record {
        Record {
            id,
            rank,
            total,
            tier,
            win_rate: win,
            pick_rate: pick,
            games,
        }
    }

    #[test]
    fn authoritative_rank_uses_provided_total() {
        let records = vec![
            record(1, Some(1), Some(10), Some(5), None, None, None),
            record(2, Some(10), Some(10), Some(1), None, None, None),
        ];
        let scored = rank_records(&records);
        assert!((scored[&1].2 - 1.0).abs() < 1e-9);
        assert!((scored[&2].2 - 0.0).abs() < 1e-9);
    }

    #[test]
    fn tier_priority_uses_pick_rate_not_win_rate() {
        let records = vec![
            record(1, None, None, Some(1), Some(0.45), Some(0.10), Some(1000)),
            record(2, None, None, Some(1), Some(0.60), Some(0.20), Some(1000)),
            record(3, None, None, Some(2), Some(0.70), Some(0.30), Some(2000)),
        ];
        let scored = rank_records(&records);
        assert_eq!(scored[&2].0, 1);
        assert_eq!(scored[&1].0, 2);
        assert_eq!(scored[&3].0, 3);
    }

    #[test]
    fn legacy_score_includes_sample_size() {
        let records = vec![
            record(1, None, None, None, Some(0.60), Some(0.10), Some(1000)),
            record(2, None, None, None, Some(0.50), Some(0.20), Some(0)),
        ];
        let scored = rank_records(&records);
        assert!((scored[&1].2 - 0.58).abs() < 1e-9);
        assert!((scored[&2].2 - 0.34).abs() < 1e-9);
    }
}
