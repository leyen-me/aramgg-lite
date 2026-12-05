use crate::image_raw::RawImage;
use crate::ocr::layout::{
    AugmentCardLayout, Region, individual_title_regions, reroll_button_regions,
};

const OCR_TITLE_ACTIVITY_SAMPLE_WIDTH: usize = 160;
const OCR_TITLE_ACTIVITY_SAMPLE_HEIGHT: usize = 50;
const OCR_TITLE_ACTIVE_BRIGHT_RATIO: f64 = 0.012;
const OCR_TITLE_WEAK_BRIGHT_RATIO: f64 = 0.004;
const OCR_TITLE_DARK_RATIO: f64 = 0.72;

const AUGMENT_REROLL_BUTTON_SAMPLE_WIDTH: usize = 120;
const AUGMENT_REROLL_BUTTON_SAMPLE_HEIGHT: usize = 48;
const AUGMENT_REROLL_BUTTON_MIN_RATIO: f64 = 0.08;
const AUGMENT_MUTED_REROLL_EDGE_MIN_CONTRAST: f64 = 7.0;
const AUGMENT_REROLL_BUTTON_MIN_VISIBLE_SLOTS: usize = 2;

#[derive(Debug, Clone, serde::Serialize)]
pub struct TitleActivitySample {
    pub bright_ratio: f64,
    pub dark_ratio: f64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TitleActivity {
    pub likely: bool,
    pub strong_regions: usize,
    pub weak_regions: usize,
    pub samples: Vec<TitleActivitySample>,
}

pub fn title_activity(image: &RawImage, layout: AugmentCardLayout) -> TitleActivity {
    let samples: Vec<TitleActivitySample> =
        individual_title_regions(image.width as f64, image.height as f64, layout)
            .iter()
            .map(|region| measure_title_region_activity(image, region))
            .collect();

    let strong_regions = samples
        .iter()
        .filter(|sample| sample.bright_ratio >= OCR_TITLE_ACTIVE_BRIGHT_RATIO)
        .count();
    let weak_regions = samples
        .iter()
        .filter(|sample| {
            sample.bright_ratio >= OCR_TITLE_WEAK_BRIGHT_RATIO
                && sample.dark_ratio >= OCR_TITLE_DARK_RATIO
        })
        .count();
    let likely = strong_regions >= 2 || weak_regions >= 2;
    TitleActivity {
        likely,
        strong_regions,
        weak_regions,
        samples,
    }
}

fn measure_title_region_activity(image: &RawImage, region: &Region) -> TitleActivitySample {
    let crop = image.crop(region.left, region.top, region.width, region.height);
    let sample = crop.resize(
        OCR_TITLE_ACTIVITY_SAMPLE_WIDTH,
        OCR_TITLE_ACTIVITY_SAMPLE_HEIGHT,
    );
    let mut bright = 0usize;
    let mut dark = 0usize;
    for pixel in sample.data.as_chunks::<3>().0 {
        let (r, g, b) = (pixel[0], pixel[1], pixel[2]);
        if r > 180 && g > 180 && b > 170 {
            bright += 1;
        }
        if r.max(g).max(b) < 55 {
            dark += 1;
        }
    }
    let count = sample.width * sample.height;
    TitleActivitySample {
        bright_ratio: bright as f64 / count as f64,
        dark_ratio: dark as f64 / count as f64,
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RerollButtonSample {
    pub name: String,
    pub button_like_ratio: f64,
    pub dark_ratio: f64,
    pub active: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RerollButtons {
    pub visible: bool,
    pub active_slots: Vec<usize>,
    pub samples: Vec<RerollButtonSample>,
}

pub fn reroll_buttons(image: &RawImage, layout: AugmentCardLayout) -> RerollButtons {
    let samples: Vec<RerollButtonSample> =
        reroll_button_regions(image.width as f64, image.height as f64, layout)
            .iter()
            .map(|region| measure_reroll_button(image, region, layout))
            .collect();
    let active_slots: Vec<usize> = samples
        .iter()
        .enumerate()
        .filter_map(|(index, sample)| sample.active.then_some(index))
        .collect();
    RerollButtons {
        visible: active_slots.len() >= AUGMENT_REROLL_BUTTON_MIN_VISIBLE_SLOTS,
        active_slots,
        samples,
    }
}

fn measure_reroll_button(
    image: &RawImage,
    region: &Region,
    layout: AugmentCardLayout,
) -> RerollButtonSample {
    let crop = image.crop(region.left, region.top, region.width, region.height);
    let sample = crop.resize(
        AUGMENT_REROLL_BUTTON_SAMPLE_WIDTH,
        AUGMENT_REROLL_BUTTON_SAMPLE_HEIGHT,
    );
    let pixel_count = sample.width * sample.height;
    let mut button_like = 0usize;
    let mut dark = 0usize;

    for pixel in sample.data.as_chunks::<3>().0 {
        let (red, green, blue) = (pixel[0] as f64, pixel[1] as f64, pixel[2] as f64);
        let max = red.max(green).max(blue);
        let min = red.min(green).min(blue);
        let spread = max - min;

        let gray_button = (65.0..=190.0).contains(&max) && spread <= 60.0;
        let gold_button = red >= 100.0 && (70.0..=190.0).contains(&green) && blue <= 135.0;
        let cyan_button = green >= 105.0 && blue >= 105.0 && red <= 120.0;
        let bright_border = max >= 145.0 && min >= 105.0 && spread <= 85.0;

        if gray_button || gold_button || cyan_button || bright_border {
            button_like += 1;
        }
        if max < 45.0 {
            dark += 1;
        }
    }

    let button_like_ratio = button_like as f64 / pixel_count as f64;
    let mut muted_button_visible = false;
    if layout.modern && button_like_ratio < AUGMENT_REROLL_BUTTON_MIN_RATIO {
        let left = (sample.width as f64 * 0.22).floor() as usize;
        let right = (sample.width as f64 * 0.78).ceil() as usize;
        let mut row_brightness = Vec::with_capacity(sample.height);
        for row in 0..sample.height {
            let mut total = 0.0;
            for col in left..right.min(sample.width) {
                let offset = (row * sample.width + col) * 3;
                total += (sample.data[offset] as f64
                    + sample.data[offset + 1] as f64
                    + sample.data[offset + 2] as f64)
                    / 3.0;
            }
            row_brightness.push(total / (right - left).max(1) as f64);
        }
        if row_brightness.len() >= 35 {
            let top_edge = row_brightness[3..15]
                .iter()
                .copied()
                .fold(f64::MIN, f64::max);
            let interior: f64 = row_brightness[17..35].iter().sum::<f64>() / 18.0;
            muted_button_visible = top_edge - interior >= AUGMENT_MUTED_REROLL_EDGE_MIN_CONTRAST;
        }
    }

    RerollButtonSample {
        name: region.name.clone(),
        button_like_ratio,
        dark_ratio: dark as f64 / pixel_count as f64,
        active: button_like_ratio >= AUGMENT_REROLL_BUTTON_MIN_RATIO || muted_button_visible,
    }
}
