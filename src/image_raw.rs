use anyhow::{Context, Result};
use image::{DynamicImage, GenericImageView, RgbImage};
use std::path::Path;

/// Decoded image kept as tightly packed RGB (3 channels).
#[derive(Clone)]
pub struct RawImage {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl RawImage {
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        let image = image::open(path.as_ref())
            .with_context(|| format!("failed to decode image {}", path.as_ref().display()))?;
        Ok(Self::from_dynamic(image))
    }

    pub fn from_rgb(width: usize, height: usize, data: Vec<u8>) -> Self {
        debug_assert_eq!(data.len(), width * height * 3);
        Self {
            width,
            height,
            data,
        }
    }

    pub fn from_dynamic(image: DynamicImage) -> Self {
        let (width, height) = image.dimensions();
        let rgb = image.to_rgb8();
        Self {
            width: width as usize,
            height: height as usize,
            data: rgb.into_raw(),
        }
    }

    #[inline]
    pub fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let offset = (y * self.width + x) * 3;
        [
            self.data[offset],
            self.data[offset + 1],
            self.data[offset + 2],
        ]
    }

    /// Integer crop with the same clamping behaviour as the original sharp pipeline.
    pub fn crop(&self, left: f64, top: f64, width: f64, height: f64) -> Self {
        let left = clamp_coord(left, self.width);
        let top = clamp_coord(top, self.height);
        let right = (left as f64 + width).round().max(left as f64 + 1.0);
        let bottom = (top as f64 + height).round().max(top as f64 + 1.0);
        let right = (right as usize).min(self.width);
        let bottom = (bottom as usize).min(self.height);
        let crop_width = right.saturating_sub(left).max(1);
        let crop_height = bottom.saturating_sub(top).max(1);

        let mut data = Vec::with_capacity(crop_width * crop_height * 3);
        for y in top..top + crop_height {
            let start = (y * self.width + left) * 3;
            data.extend_from_slice(&self.data[start..start + crop_width * 3]);
        }
        Self {
            width: crop_width,
            height: crop_height,
            data,
        }
    }

    pub fn resize(&self, width: usize, height: usize) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        if width == self.width && height == self.height {
            return self.clone();
        }
        let image = RgbImage::from_raw(self.width as u32, self.height as u32, self.data.clone())
            .expect("raw image buffer size is consistent");
        let resized = image::imageops::resize(
            &image,
            width as u32,
            height as u32,
            image::imageops::FilterType::Lanczos3,
        );
        Self {
            width,
            height,
            data: resized.into_raw(),
        }
    }

    /// Unsharp-style sharpen roughly matching sharp().sharpen().
    pub fn sharpen(&self) -> Self {
        if self.width < 3 || self.height < 3 {
            return self.clone();
        }
        let mut data = self.data.clone();
        for y in 1..self.height - 1 {
            for x in 1..self.width - 1 {
                for channel in 0..3 {
                    let at = |dx: usize, dy: usize| -> i32 {
                        let offset = ((y + dy - 1) * self.width + (x + dx - 1)) * 3 + channel;
                        self.data[offset] as i32
                    };
                    let center = at(1, 1);
                    let value = 5 * center - at(0, 1) - at(2, 1) - at(1, 0) - at(1, 2);
                    let offset = (y * self.width + x) * 3 + channel;
                    data[offset] = value.clamp(0, 255) as u8;
                }
            }
        }
        Self {
            width: self.width,
            height: self.height,
            data,
        }
    }
}

fn clamp_coord(value: f64, max: usize) -> usize {
    value.round().max(0.0).min(max.saturating_sub(1) as f64) as usize
}

#[allow(dead_code)]
pub fn debug_write(image: &RawImage, path: impl AsRef<Path>) -> Result<()> {
    let rgb = RgbImage::from_raw(image.width as u32, image.height as u32, image.data.clone())
        .context("raw buffer does not match dimensions")?;
    rgb.save(path)?;
    Ok(())
}
