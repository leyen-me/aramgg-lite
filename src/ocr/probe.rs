use crate::image_raw::RawImage;

/// Region of the screen that contains the augment card top borders.
/// Coordinates are percentages of the monitor, so they follow any resolution.
pub const PROBE_X_PERCENT: u32 = 20;
pub const PROBE_Y_PERCENT: u32 = 8;
pub const PROBE_WIDTH_PERCENT: u32 = 60;
pub const PROBE_HEIGHT_PERCENT: u32 = 30;

pub fn probe_rect(width: u32, height: u32) -> (u32, u32, u32, u32) {
    let x = (width * PROBE_X_PERCENT / 100).min(width.saturating_sub(1));
    let y = (height * PROBE_Y_PERCENT / 100).min(height.saturating_sub(1));
    let w = (width * PROBE_WIDTH_PERCENT / 100).max(1).min(width - x);
    let h = (height * PROBE_HEIGHT_PERCENT / 100).max(1).min(height - y);
    (x, y, w, h)
}

/// Cheap "augment cards may be on screen" check. It looks for at least two
/// long, bright horizontal runs (card top borders) in a mostly dark probe
/// region. The full frame gate still confirms before OCR runs.
pub fn augment_probe(region: &RawImage) -> bool {
    if region.width < 64 || region.height < 24 {
        return false;
    }
    let min_run = (region.width as f32 * 0.05).max(24.0) as usize;
    let mut bright_pixels = 0usize;
    let mut found_card_row = false;

    for y in 0..region.height {
        let mut runs = 0usize;
        let mut lengths: Vec<usize> = Vec::new();
        let mut start: Option<usize> = None;
        for x in 0..region.width {
            let [r, g, b] = region.pixel(x, y);
            let luminance = (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000;
            if luminance >= 110 {
                bright_pixels += 1;
                if start.is_none() {
                    start = Some(x);
                }
            } else if let Some(begin) = start.take() {
                let length = x - begin;
                if length >= min_run {
                    runs += 1;
                    lengths.push(length);
                }
            }
        }
        if let Some(begin) = start {
            let length = region.width - begin;
            if length >= min_run {
                runs += 1;
                lengths.push(length);
            }
        }

        // Card top borders sit in the upper part of the probe band. Evaluate
        // every row so a bright HUD line above the cards cannot mask them.
        if runs >= 3 && y as f32 / region.height as f32 <= 0.65 {
            lengths.sort_unstable_by(|a, b| b.cmp(a));
            if lengths[0] as f32 / lengths[2].max(1) as f32 <= 1.45 {
                found_card_row = true;
            }
        }
    }

    if !found_card_row {
        return false;
    }

    let bright_ratio = bright_pixels as f32 / (region.width * region.height) as f32;
    bright_ratio < 0.21
}
