use anyhow::{Context, Result, anyhow};
use xcap::{Monitor, Window};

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

pub type WindowInfo = (String, String, bool, u32, u32);

pub fn list_windows() -> Result<Vec<WindowInfo>> {
    let windows = Window::all().context("failed to enumerate windows")?;
    Ok(windows
        .iter()
        .map(|window| {
            (
                window.title().unwrap_or_default(),
                window.app_name().unwrap_or_default(),
                window.is_minimized().unwrap_or(false),
                window.width().unwrap_or(0),
                window.height().unwrap_or(0),
            )
        })
        .collect())
}

pub fn capture_window(title_substring: &str) -> Result<RawImage> {
    let windows = Window::all().context("failed to enumerate windows")?;
    let needle = title_substring.to_lowercase();
    let window = windows
        .iter()
        .find(|window| {
            let title = window.title().unwrap_or_default().to_lowercase();
            let app = window.app_name().unwrap_or_default().to_lowercase();
            title.contains(&needle) || app.contains(&needle)
        })
        .ok_or_else(|| anyhow!("window matching `{title_substring}` not found"))?;
    let image = window.capture_image().context("window capture failed")?;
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
