use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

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
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let line = format!("[{seconds}] {message}\n");
    eprintln!("{}", line.trim_end());
    if let Some(Some(path)) = LOG_PATH.get()
        && let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path)
    {
        let _ = file.write_all(line.as_bytes());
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
