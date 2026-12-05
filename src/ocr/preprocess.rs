use crate::image_raw::RawImage;
use crate::ocr::layout::{AugmentCardLayout, Region, title_regions};

const REC_HEIGHT: usize = 48;

pub struct PreparedRow {
    pub slot: usize,
    pub rect: (f64, f64, f64, f64),
    pub raw: RawImage,
}

/// Crop and upscale the three title strips exactly like the original title stack.
pub fn title_rows(image: &RawImage, layout: AugmentCardLayout) -> Vec<PreparedRow> {
    title_regions(image.width as f64, image.height as f64, layout)
        .iter()
        .enumerate()
        .map(|(slot, region)| prepare_row(image, region, slot))
        .collect()
}

fn prepare_row(image: &RawImage, region: &Region, slot: usize) -> PreparedRow {
    let crop = image.crop(region.left, region.top, region.width, region.height);
    let target_width = (crop.width as f64 * region.scale).round().max(1.0) as usize;
    let target_height = (crop.height as f64 * region.scale).round().max(1.0) as usize;
    let mut resized = crop.resize(target_width, target_height);
    if region.sharpen {
        resized = resized.sharpen();
    }
    PreparedRow {
        slot,
        rect: (region.left, region.top, region.width, region.height),
        raw: resized,
    }
}

pub struct RecInput {
    pub data: Vec<f32>,
    pub width: usize,
    pub height: usize,
}

/// PaddleOCR RecResizeImg: resize to height 48, keep aspect ratio, BGR, mean/std 0.5.
pub fn to_rec_tensor(row: &RawImage) -> RecInput {
    // The title strip is much wider than the actual text. A tight bright-text
    // crop makes short two-character names (灵巧, 夜狩, ...) fill the rec input.
    let row = tighten_to_text(row);
    let height = REC_HEIGHT;
    let ratio = row.width as f64 / row.height.max(1) as f64;
    let width = ((height as f64 * ratio).ceil() as usize).max(1);
    let resized = row.resize(width, height);
    let width = width.max(1);

    // Pad the width to a multiple of 32; the model tolerates dynamic widths, the
    // padding just keeps the tensor shape conventional for PaddleOCR.
    let padded_width = width.div_ceil(32) * 32;
    let mut data = vec![0.0_f32; 3 * height * padded_width];
    let plane = height * padded_width;
    for y in 0..height {
        for x in 0..padded_width {
            if x >= width {
                // PaddleOCR pads the normalized tensor with zeros (mid gray).
                continue;
            }
            let pixel = resized.pixel(x, y);
            let base = y * padded_width + x;
            data[base] = (pixel[2] as f32 / 255.0 - 0.5) / 0.5;
            data[plane + base] = (pixel[1] as f32 / 255.0 - 0.5) / 0.5;
            data[2 * plane + base] = (pixel[0] as f32 / 255.0 - 0.5) / 0.5;
        }
    }

    RecInput {
        data,
        width: padded_width,
        height,
    }
}

fn tighten_to_text(row: &RawImage) -> RawImage {
    let Some((left, top, right, bottom)) = bright_text_bounds(row) else {
        return row.clone();
    };
    let text_width = right.saturating_sub(left);
    let text_height = bottom.saturating_sub(top);
    if text_width < 8 || text_height < 6 {
        return row.clone();
    }
    let margin_x = (text_width as f64 * 0.18).ceil() as usize + 6;
    let margin_y = (text_height as f64 * 0.45).ceil() as usize + 5;
    let left = left.saturating_sub(margin_x);
    let top = top.saturating_sub(margin_y);
    let right = (right + margin_x).min(row.width);
    let bottom = (bottom + margin_y).min(row.height);
    row.crop(
        left as f64,
        top as f64,
        (right - left).max(1) as f64,
        (bottom - top).max(1) as f64,
    )
}

fn bright_text_bounds(row: &RawImage) -> Option<(usize, usize, usize, usize)> {
    if row.width < 8 || row.height < 8 {
        return None;
    }
    let x_start = row.width * 8 / 100;
    let x_end = row.width * 92 / 100;
    let y_start = row.height * 5 / 100;
    let y_end = row.height * 80 / 100;

    let mut min_x = usize::MAX;
    let mut min_y = usize::MAX;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut hits = 0usize;
    for y in y_start..y_end {
        for x in x_start..x_end {
            let [r, g, b] = row.pixel(x, y);
            let luminance = (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000;
            if luminance >= 140 {
                hits += 1;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
    }
    if hits < 20 || min_x == usize::MAX {
        return None;
    }
    Some((min_x, min_y, max_x + 1, max_y + 1))
}
