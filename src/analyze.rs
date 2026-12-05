use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::data::AugmentTable;
use crate::image_raw::RawImage;
use crate::ocr::activity::{RerollButtons, TitleActivity, reroll_buttons, title_activity};
use crate::ocr::engine::RecEngine;
use crate::ocr::frame_gate::detect_layout;
use crate::ocr::layout::LEGACY_THREE_CARD_LAYOUT;
use crate::ocr::matcher::{is_likely_title_slot_text, match_text};
use crate::ocr::preprocess::title_rows;

#[derive(Debug, Serialize)]
pub struct MatchedAugment {
    pub id: u32,
    pub name: String,
    pub rarity: u32,
    pub rarity_name: String,
    pub icon_url: Option<String>,
    pub win_rate: Option<f64>,
    pub pick_rate: Option<f64>,
    pub tier: Option<u32>,
    pub recommend_score: Option<f64>,
    pub rank: Option<u32>,
    pub total: Option<u32>,
    pub detected_slot: usize,
    pub confidence: f64,
    pub matched_text: String,
}

#[derive(Debug, Serialize)]
pub struct SlotResult {
    pub slot: usize,
    pub text: String,
    pub matched_id: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct GateInfo {
    pub title_activity: TitleActivity,
    pub reroll_buttons: Option<RerollButtons>,
    pub ocr_skipped_reason: Option<String>,
    pub card_frames_visible: bool,
}

#[derive(Debug, Serialize)]
pub struct AnalysisResult {
    pub slot_count: usize,
    pub card_count: usize,
    pub is_augment_phase: bool,
    pub layout_modern: bool,
    pub layout_detected: bool,
    pub card_width_ratio: f64,
    pub gap_ratio: f64,
    /// Measured left/right edges of each card, normalized to the frame width.
    pub card_edges: Vec<(f32, f32)>,
    pub analysis_ms: f64,
    pub ocr_ms: f64,
    pub ocr_engine: &'static str,
    pub augments: Vec<MatchedAugment>,
    pub slots: Vec<SlotResult>,
    pub gate: GateInfo,
}

#[derive(Debug, Serialize)]
pub struct GateResult {
    pub slot_count: usize,
    pub likely: bool,
    pub reroll_visible: bool,
    pub layout_detected: bool,
    pub title_activity: TitleActivity,
    pub reroll_buttons: RerollButtons,
}

pub fn gate(image: &RawImage) -> GateResult {
    let detected = detect_layout(image);
    let layout = detected.unwrap_or(LEGACY_THREE_CARD_LAYOUT);
    let activity = title_activity(image, layout);
    let buttons = reroll_buttons(image, layout);
    GateResult {
        slot_count: layout.slot_count,
        // The small gate frame only needs one candidate region.
        likely: activity.strong_regions >= 1 || activity.weak_regions >= 1,
        reroll_visible: buttons.visible,
        layout_detected: detected.is_some(),
        title_activity: activity,
        reroll_buttons: buttons,
    }
}

pub fn analyze(
    image: &RawImage,
    table: &AugmentTable,
    engine: &mut RecEngine,
) -> Result<AnalysisResult> {
    let started = std::time::Instant::now();
    let detected = detect_layout(image);
    let layout = detected.unwrap_or(LEGACY_THREE_CARD_LAYOUT);
    let card_edges = crate::ocr::card_edges::detect_card_spans(image, layout)
        .unwrap_or_else(|| ratio_spans(layout));
    let activity = title_activity(image, layout);
    let mut gate = GateInfo {
        title_activity: activity.clone(),
        reroll_buttons: None,
        ocr_skipped_reason: None,
        card_frames_visible: detected.is_some(),
    };

    if !activity.likely {
        gate.ocr_skipped_reason = Some("no-likely-title-activity".into());
        return Ok(empty_result(layout, detected.is_some(), gate, card_edges));
    }

    let buttons = reroll_buttons(image, layout);
    gate.reroll_buttons = Some(buttons.clone());
    if !buttons.visible {
        gate.ocr_skipped_reason = Some("no-visible-reroll-buttons".into());
        return Ok(empty_result(layout, detected.is_some(), gate, card_edges));
    }

    let rows = title_rows(image, layout);
    let mut slot_texts = Vec::with_capacity(rows.len());
    let mut ocr_ms = 0.0;
    for row in &rows {
        let ocr_started = std::time::Instant::now();
        let recognition = engine.recognize(&row.raw)?;
        ocr_ms += ocr_started.elapsed().as_secs_f64() * 1000.0;
        slot_texts.push(recognition);
    }

    let mut augments: Vec<MatchedAugment> = Vec::new();
    let mut slots: Vec<SlotResult> = Vec::with_capacity(layout.slot_count);
    let mut seen_ids: Vec<u32> = Vec::new();
    let mut seen_slots: Vec<usize> = Vec::new();

    for (slot, recognition) in slot_texts.iter().enumerate() {
        let raw_text = recognition.text.trim().to_string();
        if raw_text.is_empty() {
            slots.push(SlotResult {
                slot,
                text: String::new(),
                matched_id: None,
            });
            continue;
        }

        let matches = match_text(&raw_text, table);
        let chosen = matches
            .iter()
            .find(|candidate| {
                let augment = table.get(candidate.augment_index);
                !seen_ids.contains(&augment.id)
            })
            .cloned();

        let Some(chosen) = chosen else {
            slots.push(SlotResult {
                slot,
                text: raw_text,
                matched_id: None,
            });
            continue;
        };

        let augment = table.get(chosen.augment_index);
        if !is_likely_title_slot_text(&raw_text, &augment.name) {
            slots.push(SlotResult {
                slot,
                text: raw_text,
                matched_id: None,
            });
            continue;
        }

        seen_ids.push(augment.id);
        seen_slots.push(slot);
        let stats = augment.stats.as_ref();
        augments.push(MatchedAugment {
            id: augment.id,
            name: augment.name.clone(),
            rarity: augment.rarity,
            rarity_name: augment.rarity_name.clone(),
            icon_url: augment.icon_url.clone(),
            win_rate: stats.and_then(|stats| stats.win_rate),
            pick_rate: stats.and_then(|stats| stats.pick_rate),
            tier: stats.and_then(|stats| stats.tier),
            recommend_score: None,
            rank: None,
            total: None,
            detected_slot: slot,
            confidence: if chosen.distance == 0 { 0.95 } else { 0.80 },
            matched_text: raw_text.clone(),
        });
        slots.push(SlotResult {
            slot,
            text: raw_text,
            matched_id: Some(augment.id),
        });
    }

    let is_augment_phase =
        augments.len() == layout.slot_count && seen_slots.iter().copied().eq(0..layout.slot_count);
    let analysis_ms = started.elapsed().as_secs_f64() * 1000.0;
    let mut result = AnalysisResult {
        slot_count: layout.slot_count,
        card_count: augments.len(),
        is_augment_phase,
        layout_modern: layout.modern,
        layout_detected: detected.is_some(),
        card_width_ratio: layout.card_width_ratio,
        gap_ratio: layout.gap_ratio,
        card_edges,
        analysis_ms,
        ocr_ms,
        ocr_engine: "paddleocr-onnx-rec",
        augments,
        slots,
        gate,
    };
    crate::recommend::apply_global(&mut result, table);
    Ok(result)
}

fn ratio_spans(layout: crate::ocr::layout::AugmentCardLayout) -> Vec<(f32, f32)> {
    let geom = crate::ocr::layout::geometry(1.0, layout);
    (0..layout.slot_count)
        .map(|index| {
            let left = geom.group_left + index as f64 * (geom.card_width + geom.card_gap);
            ((left) as f32, (left + geom.card_width) as f32)
        })
        .collect()
}

fn empty_result(
    layout: crate::ocr::layout::AugmentCardLayout,
    detected: bool,
    gate: GateInfo,
    card_edges: Vec<(f32, f32)>,
) -> AnalysisResult {
    AnalysisResult {
        slot_count: layout.slot_count,
        card_count: 0,
        is_augment_phase: false,
        layout_modern: layout.modern,
        layout_detected: detected,
        card_width_ratio: layout.card_width_ratio,
        gap_ratio: layout.gap_ratio,
        card_edges,
        analysis_ms: 0.0,
        ocr_ms: 0.0,
        ocr_engine: "paddleocr-onnx-rec",
        augments: Vec::new(),
        slots: Vec::new(),
        gate,
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BenchSample {
    file: String,
    #[serde(default)]
    expected_slot_count: Option<usize>,
    expected_card_count: usize,
    #[serde(default)]
    expected_ids: Vec<u32>,
    #[serde(default)]
    expected_names: Vec<String>,
}

pub fn bench(dir: &Path, live_table: &AugmentTable, engine: &mut RecEngine) -> Result<()> {
    let manifest_path = dir.join("manifest.json");
    let manifest_text = std::fs::read_to_string(&manifest_path)
        .with_context(|| format!("failed to read {}", manifest_path.display()))?;
    let samples: Vec<BenchSample> = serde_json::from_str(&manifest_text)?;

    // The original fixture test seeds a tiny augment table from the manifest so the
    // OCR + fuzzy-matching pipeline is validated independently of live game data.
    let mut seeded: Vec<crate::data::Augment> = Vec::new();
    for sample in &samples {
        for (index, id) in sample.expected_ids.iter().enumerate() {
            if seeded.iter().any(|augment| augment.id == *id) {
                continue;
            }
            let name = sample
                .expected_names
                .get(index)
                .cloned()
                .unwrap_or_else(|| format!("Augment {id}"));
            seeded.push(crate::data::Augment {
                id: *id,
                name,
                rarity: 1,
                rarity_name: "gold".into(),
                icon_url: None,
                key: None,
                description: None,
                stats: None,
            });
        }
    }
    let table = AugmentTable::from_augments(seeded);
    let _ = live_table;

    let mut failures = 0usize;
    for sample in &samples {
        let path = dir.join(&sample.file);
        let image = RawImage::from_path(&path)?;

        for (variant, input) in [
            ("source", image.clone()),
            ("1024x576", image.resize(1024, 576)),
        ] {
            let started = std::time::Instant::now();
            let result = analyze(&input, &table, engine)?;
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            let ids: Vec<u32> = result.augments.iter().map(|augment| augment.id).collect();
            let names: Vec<&str> = result
                .augments
                .iter()
                .map(|augment| augment.name.as_str())
                .collect();
            let mut ok =
                result.card_count == sample.expected_card_count && ids == sample.expected_ids;
            if let Some(expected_slots) = sample.expected_slot_count {
                ok &= result.slot_count == expected_slots;
            }
            if !sample.expected_names.is_empty() {
                ok &= names
                    == sample
                        .expected_names
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>();
            }
            if !ok {
                failures += 1;
            }
            println!(
                "{} {} [{variant}] cards={}/{} ids={:?} slots={} ({elapsed:.0}ms)",
                if ok { "PASS" } else { "FAIL" },
                sample.file,
                result.card_count,
                sample.expected_card_count,
                ids,
                result.slot_count
            );
            if !ok {
                println!(
                    "  expected ids={:?} names={:?}",
                    sample.expected_ids, sample.expected_names
                );
                println!("  got      names={names:?}");
                println!(
                    "  slot texts: {:?}",
                    result
                        .slots
                        .iter()
                        .map(|slot| (&slot.text, slot.matched_id))
                        .collect::<Vec<_>>()
                );
            }
        }

        if sample.expected_card_count > 0 {
            let gate_frame = image.resize(640, 360);
            let gate_result = gate(&gate_frame);
            let ok = gate_result.likely && gate_result.reroll_visible;
            if !ok {
                failures += 1;
            }
            println!(
                "{} {} [gate 640x360] likely={} reroll={}",
                if ok { "PASS" } else { "FAIL" },
                sample.file,
                gate_result.likely,
                gate_result.reroll_visible
            );
        }
    }

    if failures > 0 {
        anyhow::bail!("{failures} fixture(s) failed");
    }
    println!("all {} fixtures passed", samples.len());
    Ok(())
}
