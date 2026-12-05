use chrono::Local;
use std::fs::OpenOptions;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::sync::OnceLock;

static LOG_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

pub fn init() {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(PathBuf::from));
    let chosen = exe_dir
        .map(|dir| dir.join("aramgg-lite.log"))
        .filter(|path| {
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .is_ok()
        })
        .or_else(|| Some(std::env::temp_dir().join("aramgg-lite.log")));
    let _ = LOG_PATH.set(chosen);
}

pub fn write(message: &str) {
    let timestamp = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let plain = format!("[{timestamp}] {message}");

    if std::io::stderr().is_terminal() {
        eprintln!("{}", colorize(&timestamp, message));
    } else {
        eprintln!("{plain}");
    }

    if let Some(Some(path)) = LOG_PATH.get()
        && let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path)
    {
        let _ = file.write_all(plain.as_bytes());
        let _ = file.write_all(b"\n");
    }
}

fn colorize(timestamp: &str, message: &str) -> String {
    let timestamp = format!("\x1b[90m[{timestamp}]\x1b[0m");
    let Some(end) = message.find(']') else {
        return format!("{timestamp} {message}");
    };
    let tag = &message[..=end];
    let rest = &message[end + 1..];
    let color = tag_color(tag);
    format!("{timestamp} \x1b[{color}m{tag}\x1b[0m{rest}")
}

fn tag_color(tag: &str) -> &'static str {
    match tag {
        "[start]" => "1;32",
        "[data]" => "36",
        "[champion]" => "35",
        "[augment]" => "33",
        "[focus]" => "90",
        "[capture]" => "34",
        "[probe]" => "90",
        "[ocr]" => "32",
        "[lcu]" => "34",
        "[gate]" => "32",
        "[error]" => "31",
        "[warn]" => "33",
        _ => "0",
    }
}

/// Returns false when another ARAMGG Lite instance already owns the named mutex.
#[cfg(windows)]
pub fn acquire_single_instance() -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = "Local\\aramgg-lite-single-instance\0"
        .encode_utf16()
        .collect();
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        if handle.is_null() {
            return true;
        }
        // Intentionally leaked: the mutex must live for the whole process.
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Hide the console window only when this process owns it (double-click launch).
/// A console shared with a terminal is left alone so CLI output stays visible.
#[cfg(windows)]
pub fn hide_owned_console() {
    use windows_sys::Win32::System::Console::{GetConsoleProcessList, GetConsoleWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};

    unsafe {
        let mut processes = [0_u32; 2];
        let count = GetConsoleProcessList(processes.as_mut_ptr(), processes.len() as u32);
        if count == 1 {
            let window = GetConsoleWindow();
            if !window.is_null() {
                ShowWindow(window, SW_HIDE);
            }
        }
    }
}
