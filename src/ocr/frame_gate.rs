use crate::image_raw::RawImage;
use crate::ocr::activity::title_activity;
use crate::ocr::layout::{ALL_LAYOUTS, AugmentCardLayout, geometry};

/// Pick the layout whose card frames exist *and* whose title strips contain the
/// most readable title activity. The legacy 3-card geometry can also match
/// modern cards, but its taller title crop includes the type label and hurts OCR.
pub fn detect_layout(image: &RawImage) -> Option<AugmentCardLayout> {
    let mut best: Option<(AugmentCardLayout, f64)> = None;
    for layout in ALL_LAYOUTS {
        if !has_visible_card_frames(image, layout) {
            continue;
        }
        let activity = title_activity(image, layout);
        let bright_sum: f64 = activity
            .samples
            .iter()
            .map(|sample| sample.bright_ratio)
            .sum();
        let score = activity.strong_regions as f64 * 10.0
            + activity.weak_regions as f64 * 3.0
            + bright_sum * 100.0;
        if best
            .map(|(_, best_score)| score > best_score)
            .unwrap_or(true)
        {
            best = Some((layout, score));
        }
    }
    best.map(|(layout, _)| layout)
}

/// Port of hasVisibleAugmentCardFrames: three intact bright card frames.
pub fn has_visible_card_frames(image: &RawImage, layout: AugmentCardLayout) -> bool {
    if image.width < 48 || image.height < 32 {
        return false;
    }
    let width = image.width as f64;
    let height = image.height as f64;
    let geom = geometry(width, layout);
    let (min_r, min_g, min_b) = if layout.modern {
        (110.0, 95.0, 75.0)
    } else {
        (130.0, 110.0, 80.0)
    };

    let offset_at = |x: f64, y: f64| -> [u8; 3] {
        let px = (x.round() as i64).clamp(0, image.width as i64 - 1) as usize;
        let py = (y.round() as i64).clamp(0, image.height as i64 - 1) as usize;
        image.pixel(px, py)
    };
    let is_border = |x: f64, y: f64| -> bool {
        let [r, g, b] = offset_at(x, y);
        let max = r.max(g).max(b) as f64;
        let min = r.min(g).min(b) as f64;
        r as f64 >= min_r && g as f64 >= min_g && b as f64 >= min_b && max - min <= 120.0
    };

    let has_card_at = |left: f64| -> bool {
        let mut top_coverage = 0.0_f64;
        for row in 0..32 {
            let mut hits = 0;
            for col in 0..48 {
                let x = left + geom.card_width * (0.15 + col as f64 / 47.0 * 0.7);
                let y = height * (0.14 + row as f64 / 31.0 * 0.09);
                if is_border(x, y) {
                    hits += 1;
                }
            }
            top_coverage = top_coverage.max(hits as f64 / 48.0);
        }
        if top_coverage < 0.8 {
            return false;
        }

        for edge in [0.0_f64, 0.91] {
            let mut edge_coverage = 0.0_f64;
            for col in 0..16 {
                let mut hits = 0;
                for row in 0..32 {
                    let x = left + geom.card_width * (edge + col as f64 / 15.0 * 0.09);
                    let y = height * (0.24 + row as f64 / 31.0 * 0.11);
                    if is_border(x, y) {
                        hits += 1;
                    }
                }
                edge_coverage = edge_coverage.max(hits as f64 / 32.0);
            }
            if edge_coverage < 0.8 {
                return false;
            }
        }

        let mut dark_interior = 0;
        for row in 0..8 {
            for col in 0..8 {
                let x = left + geom.card_width * (0.2 + col as f64 / 7.0 * 0.6);
                let y = height * (0.5 + row as f64 / 7.0 * 0.1);
                let [r, g, b] = offset_at(x, y);
                if r.max(g).max(b) < 85 {
                    dark_interior += 1;
                }
            }
        }
        dark_interior as f64 / 64.0 >= 0.5
    };

    let mut visible = 0usize;
    for slot in 0..layout.slot_count {
        if has_card_at(geom.group_left + slot as f64 * (geom.card_width + geom.card_gap)) {
            visible += 1;
        }
        if visible == 3 {
            return true;
        }
        if visible + layout.slot_count - slot - 1 < 3 {
            return false;
        }
    }
    false
}
