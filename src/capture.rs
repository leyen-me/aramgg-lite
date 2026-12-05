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
        #[cfg(windows)]
        {
            let origin_x = self.monitor.x()?;
            let origin_y = self.monitor.y()?;
            let width = self.monitor.width()?;
            let height = self.monitor.height()?;
            // GDI is fast and does not open a Windows.Graphics.Capture session,
            // so it never makes the game cursor flicker. Fall back to WGC for
            // scenes GDI cannot read (for example exclusive fullscreen).
            if let Ok(image) = gdi_capture(origin_x, origin_y, width, height)
                && !is_mostly_black(&image)
            {
                return Ok(image);
            }
        }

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

    /// Probe-only capture. Uses GDI so the 10 Hz probe does not create a new
    /// Windows.Graphics.Capture session for every frame (which makes the game
    /// cursor flicker). Full OCR captures still use WGC.
    pub fn grab_probe_region(&self, x: u32, y: u32, width: u32, height: u32) -> Result<RawImage> {
        #[cfg(windows)]
        {
            let origin_x = self.monitor.x()?;
            let origin_y = self.monitor.y()?;
            gdi_capture(origin_x + x as i32, origin_y + y as i32, width, height)
        }
        #[cfg(not(windows))]
        {
            self.grab_region(x, y, width, height)
        }
    }

    pub fn size(&self) -> Result<(u32, u32)> {
        Ok((self.monitor.width()?, self.monitor.height()?))
    }
}

/// GDI screen capture for the cheap probe. It does not open a WGC session and
/// does not touch the cursor.
#[cfg(windows)]
pub fn gdi_capture(x: i32, y: i32, width: u32, height: u32) -> Result<RawImage> {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SRCCOPY, SelectObject,
    };

    if width == 0 || height == 0 {
        return Err(anyhow!("invalid GDI capture size"));
    }

    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return Err(anyhow!("GetDC failed"));
        }
        let memory_dc = CreateCompatibleDC(screen_dc);
        if memory_dc.is_null() {
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return Err(anyhow!("CreateCompatibleDC failed"));
        }

        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };

        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(
            screen_dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(memory_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return Err(anyhow!("CreateDIBSection failed"));
        }

        SelectObject(memory_dc, bitmap);
        let copied = BitBlt(
            memory_dc,
            0,
            0,
            width as i32,
            height as i32,
            screen_dc,
            x,
            y,
            SRCCOPY,
        );
        if copied == 0 {
            DeleteObject(bitmap);
            DeleteDC(memory_dc);
            ReleaseDC(std::ptr::null_mut(), screen_dc);
            return Err(anyhow!("BitBlt failed"));
        }

        let byte_len = (width as usize) * (height as usize) * 4;
        let raw = std::slice::from_raw_parts(bits as *const u8, byte_len);
        let mut data = Vec::with_capacity((width as usize) * (height as usize) * 3);
        for pixel in raw.as_chunks::<4>().0 {
            data.push(pixel[2]);
            data.push(pixel[1]);
            data.push(pixel[0]);
        }

        DeleteObject(bitmap);
        DeleteDC(memory_dc);
        ReleaseDC(std::ptr::null_mut(), screen_dc);

        Ok(RawImage::from_rgb(width as usize, height as usize, data))
    }
}

fn is_mostly_black(image: &RawImage) -> bool {
    if image.data.is_empty() {
        return true;
    }
    let mut sampled = 0usize;
    let mut dark = 0usize;
    for offset in (0..image.data.len()).step_by(48) {
        if offset + 2 >= image.data.len() {
            break;
        }
        let luminance = (image.data[offset] as u32 * 299
            + image.data[offset + 1] as u32 * 587
            + image.data[offset + 2] as u32 * 114)
            / 1000;
        if luminance < 8 {
            dark += 1;
        }
        sampled += 1;
    }
    sampled > 0 && dark as f64 / sampled as f64 > 0.98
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
