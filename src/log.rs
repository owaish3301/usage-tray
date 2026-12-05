//! A small append-only log of installs, updates, uninstalls and app starts.
//!
//! Lives in %LOCALAPPDATA%\UsageTray\log.txt, deliberately outside the install
//! folder so it survives if that folder is removed. Capped at 256 KB, with one
//! previous file kept as log.old.txt.

use std::io::Write;
use std::path::PathBuf;

const MAX_BYTES: u64 = 256 * 1024;

pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("UsageTray")
}

pub fn path() -> PathBuf {
    dir().join("log.txt")
}

fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

fn timestamp() -> String {
    let utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let t = utc + crate::win::local_offset_secs();
    let (y, mo, d) = civil(t.div_euclid(86400));
    let s = t.rem_euclid(86400);
    format!(
        "{y:04}-{mo:02}-{d:02} {:02}:{:02}:{:02}",
        s / 3600,
        s % 3600 / 60,
        s % 60
    )
}

/// Appends one line. Never fails loudly: logging must not break the app.
pub fn line(msg: impl AsRef<str>) {
    let _ = std::fs::create_dir_all(dir());
    let p = path();
    if std::fs::metadata(&p)
        .map(|m| m.len() > MAX_BYTES)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&p, dir().join("log.old.txt"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
    {
        let _ = writeln!(
            f,
            "{} [pid {} v{}] {}",
            timestamp(),
            std::process::id(),
            env!("CARGO_PKG_VERSION"),
            msg.as_ref()
        );
    }
}

/// Removes the log (used by uninstall, after its final entry).
pub fn remove() {
    let _ = std::fs::remove_dir_all(dir());
}
