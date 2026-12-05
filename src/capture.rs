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
        Ok(rgba_to_raw(image))
    }

    pub fn grab_region(&self, x: u32, y: u32, width: u32, height: u32) -> Result<RawImage> {
        let image = self
            .monitor
            .capture_region(x, y, width, height)
            .context("region capture failed")?;
        Ok(rgba_to_raw(image))
    }

    pub fn size(&self) -> Result<(u32, u32)> {
        Ok((self.monitor.width()?, self.monitor.height()?))
    }
}

fn rgba_to_raw(image: image::RgbaImage) -> RawImage {
    let (width, height) = image.dimensions();
    let mut data = Vec::with_capacity((width * height * 3) as usize);
    for pixel in image.pixels() {
        let [r, g, b, _] = pixel.0;
        data.push(r);
        data.push(g);
        data.push(b);
    }
    RawImage::from_rgb(width as usize, height as usize, data)
}

pub type WindowInfo = (String, String, bool, u32, u32);

/// True when the game window currently owns the foreground. Used to hide the
/// overlay as soon as the player Alt+Tabs to the desktop or another app.
#[cfg(windows)]
pub fn game_window_is_foreground() -> bool {
    let title = foreground_window_title().to_lowercase();
    // The in-game window is "League of Legends (TM) Client"; the launcher is
    // just "League of Legends". Require the client token so Alt+Tabbing to the
    // launcher/desktop also hides the overlay.
    let english_game = title.contains("league of legends") && title.contains("client");
    let chinese_game = title.contains("英雄联盟") && !title.contains("客户端");
    english_game || chinese_game
}

#[cfg(not(windows))]
pub fn game_window_is_foreground() -> bool {
    true
}

#[cfg(windows)]
pub fn foreground_window_title() -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};

    unsafe {
        let window = GetForegroundWindow();
        if window.is_null() {
            return String::new();
        }
        let mut buffer = [0_u16; 256];
        let len = GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32);
        let len = len.max(0) as usize;
        String::from_utf16_lossy(&buffer[..len.min(buffer.len())])
    }
}

#[cfg(not(windows))]
pub fn foreground_window_title() -> String {
    String::new()
}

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
