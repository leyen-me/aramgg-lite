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
