use anyhow::{Context, Result, anyhow};
use xcap::Monitor;

use crate::image_raw::RawImage;

pub struct Capture {
    monitor: Monitor,
}

impl Capture {
    pub fn primary() -> Result<Self> {
        let monitors = Monitor::all().context("failed to enumerate monitors")?;
        let monitor = monitors
            .iter()
            .find(|monitor| monitor.is_primary().unwrap_or(false))
            .or_else(|| monitors.first())
            .ok_or_else(|| anyhow!("no monitor found"))?
            .clone();
        Ok(Self { monitor })
    }

    pub fn grab(&self) -> Result<RawImage> {
        let image = self
            .monitor
            .capture_image()
            .context("screen capture failed")?;
        let (width, height) = image.dimensions();
        let mut data = Vec::with_capacity((width * height * 3) as usize);
        for pixel in image.pixels() {
            let [r, g, b, _] = pixel.0;
            data.push(r);
            data.push(g);
            data.push(b);
        }
        Ok(RawImage::from_rgb(width as usize, height as usize, data))
    }
}

pub fn primary_monitor_bounds() -> Result<(i32, i32, u32, u32)> {
    let monitors = Monitor::all().context("failed to enumerate monitors")?;
    let monitor = monitors
        .iter()
        .find(|monitor| monitor.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())
        .ok_or_else(|| anyhow!("no monitor found"))?;
    Ok((
        monitor.x()?,
        monitor.y()?,
        monitor.width()?,
        monitor.height()?,
    ))
}
