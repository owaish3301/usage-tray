//! Small Win32 helpers.

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_SWITCHDESKTOP, OpenInputDesktop,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, SPI_GETWORKAREA, SW_HIDE,
    SW_SHOWNOACTIVATE, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, SystemParametersInfoW,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

pub fn hwnd(w: &slint::Window) -> Option<HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let h = w.window_handle();
    let wh = h.window_handle().ok()?;
    match wh.as_raw() {
        RawWindowHandle::Win32(x) => Some(x.hwnd.get() as HWND),
        _ => None,
    }
}

/// Removes the window from the taskbar and Alt+Tab.
pub fn make_tool_window(h: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let ex = (ex | WS_EX_TOOLWINDOW as isize) & !(WS_EX_APPWINDOW as isize);
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
        ShowWindow(h, SW_HIDE);
        ShowWindow(h, SW_SHOWNOACTIVATE);
    }
}

pub fn focus(h: HWND) {
    unsafe {
        SetForegroundWindow(h);
    }
}

pub fn is_foreground(h: HWND) -> bool {
    unsafe { GetForegroundWindow() == h }
}

/// (left, top, right, bottom) of the primary monitor's work area, in physical pixels.
pub fn work_area() -> (i32, i32, i32, i32) {
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    unsafe {
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut RECT as *mut _, 0);
    }
    (r.left, r.top, r.right, r.bottom)
}

/// Makes this app's tray icon show on the taskbar instead of the `^` overflow.
/// Windows records each tray icon under HKCU\Control Panel\NotifyIconSettings; we set
/// IsPromoted=1 on our own entry only if it was never set, so a user's later "hide" sticks.
/// Returns true once our entry has been found.
pub fn promote_tray_icon() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = exe.to_string_lossy().to_lowercase();
    unsafe {
        let mut root: HKEY = std::ptr::null_mut();
        let path = wide("Control Panel\\NotifyIconSettings");
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut root) != 0 {
            return false;
        }
        let mut found = false;
        let mut i = 0u32;
        loop {
            let mut name = [0u16; 64];
            let mut len = name.len() as u32;
            let rc = RegEnumKeyExW(
                root,
                i,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc != 0 {
                break;
            }
            i += 1;
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, name.as_ptr(), 0, KEY_READ | KEY_SET_VALUE, &mut key) != 0 {
                continue;
            }
            let mut buf = [0u16; 1024];
            let mut sz = (buf.len() * 2) as u32;
            let ok = RegGetValueW(
                key,
                std::ptr::null(),
                wide("ExecutablePath").as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr() as *mut _,
                &mut sz,
            ) == 0;
            if ok {
                let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
                if String::from_utf16_lossy(&buf[..n]).to_lowercase() == exe {
                    found = true;
                    let name_v = wide("IsPromoted");
                    let exists = RegGetValueW(
                        key,
                        std::ptr::null(),
                        name_v.as_ptr(),
                        RRF_RT_REG_DWORD,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    ) == 0;
                    if !exists {
                        let one: u32 = 1;
                        RegSetValueExW(
                            key,
                            name_v.as_ptr(),
                            0,
                            REG_DWORD,
                            &one as *const u32 as *const u8,
                            4,
                        );
                    }
                }
            }
            RegCloseKey(key);
        }
        RegCloseKey(root);
        found
    }
}

/// True while the workstation is locked (the input desktop can't be opened).
pub fn is_locked() -> bool {
    unsafe {
        let d = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        if d.is_null() {
            return true;
        }
        CloseDesktop(d);
        false
    }
}

/// Tray icon size in physical pixels for the current DPI (16 at 100%, 20 at 125%, ...).
pub fn small_icon_size() -> usize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSMICON};
    let s = unsafe { GetSystemMetrics(SM_CXSMICON) };
    if s >= 16 { s as usize } else { 16 }
}

/// True when the taskbar uses the light theme.
pub fn light_taskbar() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let mut v: u32 = 0;
    let mut sz = 4u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("SystemUsesLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut v as *mut u32 as *mut _,
            &mut sz,
        )
    };
    rc == 0 && v == 1
}

// ---------- start with Windows ----------

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "UsageTray";

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn autostart_enabled() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w(RUN_KEY).as_ptr(),
            w(RUN_NAME).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) == 0
    }
}

pub fn set_autostart(on: bool) {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w(RUN_KEY).as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        ) != 0
        {
            return;
        }
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let val = w(&format!("\"{}\"", exe.display()));
                RegSetValueExW(
                    key,
                    w(RUN_NAME).as_ptr(),
                    0,
                    REG_SZ,
                    val.as_ptr() as *const u8,
                    (val.len() * 2) as u32,
                );
            }
        } else {
            RegDeleteValueW(key, w(RUN_NAME).as_ptr());
        }
        RegCloseKey(key);
    }
}

// ---------- single instance ----------

const MUTEX_NAME: &str = r"Local\UsageTray.Instance";
const EVENT_NAME: &str = r"Local\UsageTray.OpenSettings";

/// Returns false if another instance is already running.
pub fn claim_single_instance() -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, w(MUTEX_NAME).as_ptr());
        // The handle is intentionally leaked: it must live as long as the process.
        !h.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

pub fn signal_open_settings() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, w(EVENT_NAME).as_ptr());
        if !h.is_null() {
            SetEvent(h);
            CloseHandle(h);
        }
    }
}

/// Waits (blocking a background thread, no polling) for other launches to ask for Settings.
pub fn listen_open_settings(on_signal: impl Fn() + Send + 'static) {
    use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, w(EVENT_NAME).as_ptr()) } as usize;
    if h == 0 {
        return;
    }
    std::thread::spawn(move || {
        loop {
            unsafe {
                if WaitForSingleObject(h as _, INFINITE) != 0 {
                    return;
                }
            }
            on_signal();
        }
    });
}

// ---------- registry helpers (HKCU) ----------

pub fn reg_key_exists(path: &str) -> bool {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w(path).as_ptr(), 0, KEY_READ, &mut key) == 0 {
            RegCloseKey(key);
            true
        } else {
            false
        }
    }
}

fn reg_create(path: &str) -> Option<windows_sys::Win32::System::Registry::HKEY> {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            w(path).as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_SET_VALUE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        );
        if rc == 0 { Some(key) } else { None }
    }
}

pub fn reg_set_sz(path: &str, name: &str, value: &str) {
    use windows_sys::Win32::System::Registry::*;
    let Some(key) = reg_create(path) else { return };
    let v = w(value);
    unsafe {
        RegSetValueExW(
            key,
            w(name).as_ptr(),
            0,
            REG_SZ,
            v.as_ptr() as *const u8,
            (v.len() * 2) as u32,
        );
        RegCloseKey(key);
    }
}

pub fn reg_set_dword(path: &str, name: &str, value: u32) {
    use windows_sys::Win32::System::Registry::*;
    let Some(key) = reg_create(path) else { return };
    unsafe {
        RegSetValueExW(
            key,
            w(name).as_ptr(),
            0,
            REG_DWORD,
            &value as *const u32 as *const u8,
            4,
        );
        RegCloseKey(key);
    }
}

pub fn reg_delete_tree(path: &str) {
    use windows_sys::Win32::System::Registry::*;
    unsafe {
        RegDeleteTreeW(HKEY_CURRENT_USER, w(path).as_ptr());
        RegDeleteKeyW(HKEY_CURRENT_USER, w(path).as_ptr());
    }
}

pub fn set_autostart_path(on: bool, exe: &std::path::Path) {
    if on {
        reg_set_sz(RUN_KEY, RUN_NAME, &format!("\"{}\"", exe.display()));
    } else {
        use windows_sys::Win32::System::Registry::*;
        unsafe {
            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w(RUN_KEY).as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut key,
            ) == 0
            {
                RegDeleteValueW(key, w(RUN_NAME).as_ptr());
                RegCloseKey(key);
            }
        }
    }
}

// ---------- quitting a running instance (used by install/update/uninstall) ----------

const QUIT_EVENT: &str = r"Local\UsageTray.Quit";

pub fn instance_running() -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::OpenMutexW;
    unsafe {
        let h = OpenMutexW(0x0010_0000, 0, w(MUTEX_NAME).as_ptr());
        if h.is_null() {
            false
        } else {
            CloseHandle(h);
            true
        }
    }
}

pub fn signal_quit() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, w(QUIT_EVENT).as_ptr());
        if !h.is_null() {
            SetEvent(h);
            CloseHandle(h);
        }
    }
}

pub fn listen_quit(on_signal: impl Fn() + Send + 'static) {
    use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, w(QUIT_EVENT).as_ptr()) } as usize;
    if h == 0 {
        return;
    }
    std::thread::spawn(move || {
        unsafe {
            if WaitForSingleObject(h as _, INFINITE) != 0 {
                return;
            }
        }
        on_signal();
    });
}

// ---------- misc ----------

/// Groups our windows under our own app ID on the taskbar.
pub fn set_app_id(id: &str) {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    unsafe {
        SetCurrentProcessExplicitAppUserModelID(w(id).as_ptr());
    }
}

/// Yes/No question box. Returns true for Yes.
pub fn ask(title: &str, text: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_ICONQUESTION, MB_YESNO, MessageBoxW,
    };
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            w(text).as_ptr(),
            w(title).as_ptr(),
            MB_YESNO | MB_ICONQUESTION,
        ) == IDYES
    }
}

pub fn info(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            w(text).as_ptr(),
            w(title).as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

/// Seconds to add to UTC to get local time (includes daylight saving).
pub fn local_offset_secs() -> i64 {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    fn secs(t: &SYSTEMTIME) -> i64 {
        let (y, m, d) = (t.wYear as i64, t.wMonth as i64, t.wDay as i64);
        let y2 = if m <= 2 { y - 1 } else { y };
        let era = (if y2 >= 0 { y2 } else { y2 - 399 }) / 400;
        let yoe = y2 - era * 400;
        let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
        let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
        days * 86400 + t.wHour as i64 * 3600 + t.wMinute as i64 * 60 + t.wSecond as i64
    }
    unsafe {
        let mut l: SYSTEMTIME = std::mem::zeroed();
        let mut u: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut l);
        GetSystemTime(&mut u);
        // round to the nearest 15 minutes to absorb the tiny gap between the two calls
        let diff = secs(&l) - secs(&u);
        ((diff as f64 / 900.0).round() as i64) * 900
    }
}

/// Windows 11 rounded corners and a subtle border for our borderless panel.
pub fn round_corners(h: HWND) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWCP_ROUND: u32 = 2;
    let border: u32 = 0x003a3a3a; // COLORREF 0x00BBGGRR
    unsafe {
        DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &DWMWCP_ROUND as *const u32 as *const _,
            4,
        );
        DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &border as *const u32 as *const _, 4);
    }
}
