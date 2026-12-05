//! Per-user install, update and uninstall. No admin rights needed: everything
//! lives under %LOCALAPPDATA%, the Start menu of the current user and HKCU.

use crate::win;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const APP_ID: &str = "UsageTray.App";
pub const APP_NAME: &str = "Usage Tray";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const EXE_NAME: &str = "usage-tray.exe";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\UsageTray";
const APPID_KEY: &str = r"Software\Classes\AppUserModelId\UsageTray.App";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;

fn env_path(var: &str) -> PathBuf {
    PathBuf::from(std::env::var(var).unwrap_or_default())
}

pub fn install_dir() -> PathBuf {
    env_path("LOCALAPPDATA").join("Programs").join(APP_NAME)
}

pub fn installed_exe() -> PathBuf {
    install_dir().join(EXE_NAME)
}

fn shortcut_path() -> PathBuf {
    env_path("APPDATA")
        .join(r"Microsoft\Windows\Start Menu\Programs")
        .join(format!("{APP_NAME}.lnk"))
}

fn same_file(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        std::fs::canonicalize(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .to_lowercase()
    };
    norm(a) == norm(b)
}

pub fn is_installed() -> bool {
    installed_exe().exists()
}

pub fn running_from_install_dir() -> bool {
    std::env::current_exe()
        .map(|e| same_file(&e, &installed_exe()))
        .unwrap_or(false)
}

/// The app ID to send notifications under: ours once registered, otherwise a
/// built-in one so toasts still appear when running without installing.
pub fn toast_app_id() -> &'static str {
    if win::reg_key_exists(APPID_KEY) {
        APP_ID
    } else {
        tauri_winrt_notification::Toast::POWERSHELL_APP_ID
    }
}

/// Stops a running instance (if any) and waits for it to exit.
fn stop_running_instance() {
    if !win::instance_running() {
        return;
    }
    crate::log::line("asking the running instance to quit");
    win::signal_quit();
    for _ in 0..40 {
        if !win::instance_running() {
            crate::log::line("running instance exited");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    crate::log::line("WARNING: running instance did not exit within 4s");
}

/// Installs (or updates) the current executable for this user. Returns the installed exe path.
pub fn install(start_with_windows: bool) -> Result<PathBuf, String> {
    let src = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = install_dir();
    let exe = installed_exe();
    crate::log::line(format!(
        "install: from {} to {} (start with Windows: {start_with_windows})",
        src.display(),
        exe.display()
    ));
    stop_running_instance();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;

    // The old copy may take a moment to release its file lock.
    let mut last_err = String::new();
    let mut copied = false;
    for _ in 0..20 {
        match std::fs::copy(&src, &exe) {
            Ok(_) => {
                copied = true;
                break;
            }
            Err(e) => {
                last_err = e.to_string();
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    }
    if !copied {
        crate::log::line(format!("install FAILED: copy error: {last_err}"));
        return Err(format!("Couldn't copy the app: {last_err}"));
    }

    let ico = dir.join("icon.ico");
    let _ = std::fs::write(&ico, crate::icon::app_ico_bytes());

    // Notification identity: name and icon shown on toasts.
    win::reg_set_sz(APPID_KEY, "DisplayName", APP_NAME);
    win::reg_set_sz(APPID_KEY, "IconUri", &ico.to_string_lossy());

    create_shortcut(&exe);

    // Installed apps entry.
    let exe_s = exe.to_string_lossy().to_string();
    win::reg_set_sz(UNINSTALL_KEY, "DisplayName", APP_NAME);
    win::reg_set_sz(UNINSTALL_KEY, "DisplayVersion", VERSION);
    win::reg_set_sz(UNINSTALL_KEY, "Publisher", APP_NAME);
    win::reg_set_sz(UNINSTALL_KEY, "DisplayIcon", &format!("{exe_s},0"));
    win::reg_set_sz(UNINSTALL_KEY, "InstallLocation", &dir.to_string_lossy());
    win::reg_set_sz(
        UNINSTALL_KEY,
        "UninstallString",
        &format!("\"{exe_s}\" --uninstall"),
    );
    win::reg_set_sz(
        UNINSTALL_KEY,
        "QuietUninstallString",
        &format!("\"{exe_s}\" --uninstall --quiet"),
    );
    win::reg_set_dword(UNINSTALL_KEY, "NoModify", 1);
    win::reg_set_dword(UNINSTALL_KEY, "NoRepair", 1);
    let kb = std::fs::metadata(&exe)
        .map(|m| (m.len() / 1024) as u32)
        .unwrap_or(0);
    win::reg_set_dword(UNINSTALL_KEY, "EstimatedSize", kb);

    win::set_autostart_path(start_with_windows, &exe);
    crate::log::line(format!(
        "install: done (shortcut present: {})",
        shortcut_path().exists()
    ));
    Ok(exe)
}

fn create_shortcut(exe: &Path) {
    let q = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{lnk}');$s.TargetPath='{exe}';$s.WorkingDirectory='{dir}';$s.IconLocation='{exe},0';$s.Description='Claude Code usage in your taskbar';$s.Save()",
        lnk = q(&shortcut_path()),
        exe = q(exe),
        dir = q(exe.parent().unwrap_or(Path::new("."))),
    );
    let _ = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

/// Starts the installed copy and returns immediately.
pub fn launch_installed(extra: &[&str]) {
    let r = Command::new(installed_exe())
        .args(extra)
        .creation_flags(DETACHED_PROCESS)
        .spawn();
    crate::log::line(format!(
        "launch installed copy {extra:?}: {}",
        if r.is_ok() { "ok" } else { "FAILED" }
    ));
}

/// Removes everything the app created for this user.
pub fn uninstall() {
    crate::log::line(format!(
        "uninstall: started by {}",
        std::env::current_exe()
            .map(|e| e.display().to_string())
            .unwrap_or_default()
    ));
    stop_running_instance();
    win::set_autostart_path(false, &installed_exe());
    win::reg_delete_tree(APPID_KEY);
    win::reg_delete_tree(UNINSTALL_KEY);
    let _ = std::fs::remove_file(shortcut_path());
    let _ = std::fs::remove_dir_all(env_path("APPDATA").join("usage-tray"));

    // We may be running from the install folder: delete it after we exit.
    let dir = install_dir();
    if running_from_install_dir() {
        let d = dir.display();
        let cmd = format!(
            "ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{d}\" & if exist \"{d}\" (ping -n 4 127.0.0.1 >nul & rmdir /s /q \"{d}\")"
        );
        // Break away from any job object so the cleanup outlives this process.
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        // cmd.exe has its own quoting rules: pass the line verbatim (/S strips the outer quotes).
        let spawn = |flags: u32| {
            Command::new("cmd.exe")
                .raw_arg(format!("/S /C \"{cmd}\""))
                .creation_flags(flags)
                .spawn()
        };
        if spawn(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB).is_err() {
            let _ = spawn(CREATE_NO_WINDOW);
        }
        crate::log::line(format!("uninstall: scheduled removal of {d} after exit"));
    } else {
        let r = std::fs::remove_dir_all(&dir);
        crate::log::line(format!("uninstall: removed {}: {r:?}", dir.display()));
    }
    // Last step: the log goes too, so nothing is left behind.
    crate::log::remove();
}
