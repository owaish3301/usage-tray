//! Automatic updates from GitHub Releases.
//!
//! A release must contain the app as `UsageTray-<version>.exe` and a `SHA256SUMS.txt`
//! with a line `<sha256>  UsageTray-<version>.exe`. Downloads that don't match the
//! published checksum are discarded.

use crate::install::VERSION;
use sha2::{Digest, Sha256};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

pub const REPO: &str = "owaish3301/usage-tray";

pub struct Release {
    pub version: String,
    exe_name: String,
    exe_url: String,
    sums_url: String,
}

fn parse_ver(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u32>().ok());
    Some((
        it.next()??,
        it.next().flatten().unwrap_or(0),
        it.next().flatten().unwrap_or(0),
    ))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_ver(candidate), parse_ver(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

fn get(url: &str) -> Result<minreq::Response, String> {
    let r = minreq::get(url)
        .with_header("User-Agent", format!("usage-tray/{VERSION}"))
        .with_header("Accept", "application/vnd.github+json")
        .with_timeout(60)
        .send()
        .map_err(|_| "Couldn't reach GitHub.".to_string())?;
    if r.status_code != 200 {
        return Err(format!("GitHub returned HTTP {}.", r.status_code));
    }
    Ok(r)
}

/// Returns the latest release if it is newer than this build.
pub fn check() -> Result<Option<Release>, String> {
    let r = get(&format!(
        "https://api.github.com/repos/{REPO}/releases/latest"
    ))?;
    let v: serde_json::Value =
        serde_json::from_str(r.as_str().unwrap_or("")).map_err(|_| "Bad response from GitHub.")?;
    let tag = v["tag_name"].as_str().unwrap_or("");
    if !is_newer(tag, VERSION) {
        return Ok(None);
    }
    crate::log::line(format!("update: found {tag}"));
    let assets = v["assets"].as_array().cloned().unwrap_or_default();
    let find = |pred: &dyn Fn(&str) -> bool| {
        assets.iter().find_map(|a| {
            let name = a["name"].as_str()?;
            let url = a["browser_download_url"].as_str()?;
            pred(name).then(|| (name.to_string(), url.to_string()))
        })
    };
    let (exe_name, exe_url) = find(&|n| n.starts_with("UsageTray-") && n.ends_with(".exe"))
        .ok_or("The latest release has no app download.")?;
    let (_, sums_url) = find(&|n| n.eq_ignore_ascii_case("SHA256SUMS.txt"))
        .ok_or("The latest release has no checksum file.")?;
    Ok(Some(Release {
        version: tag.trim_start_matches('v').to_string(),
        exe_name,
        exe_url,
        sums_url,
    }))
}

/// Downloads the release and verifies its checksum. Returns the path of the verified exe.
pub fn download(rel: &Release) -> Result<PathBuf, String> {
    let sums = get(&rel.sums_url)?;
    let sums = sums.as_str().unwrap_or("");
    let expected = sums
        .lines()
        .find_map(|l| {
            let mut p = l.split_whitespace();
            let hash = p.next()?;
            let name = p.next()?.trim_start_matches('*');
            (name == rel.exe_name).then(|| hash.to_lowercase())
        })
        .ok_or("Checksum for the update not found.")?;

    let bin = get(&rel.exe_url)?;
    let bytes = bin.as_bytes();
    let actual: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual != expected {
        crate::log::line(format!(
            "update: checksum MISMATCH for {} (expected {expected}, got {actual})",
            rel.exe_name
        ));
        return Err("Downloaded update failed verification and was discarded.".into());
    }
    let path = std::env::temp_dir().join(format!("usage-tray-update-{}.exe", rel.version));
    std::fs::write(&path, bytes).map_err(|e| format!("Couldn't save the update: {e}"))?;
    crate::log::line(format!(
        "update: downloaded and verified {}",
        path.display()
    ));
    Ok(path)
}

/// Starts the verified update. It closes this instance, installs itself and relaunches.
pub fn apply(path: &PathBuf, autostart: bool) -> Result<(), String> {
    crate::log::line(format!("update: starting {}", path.display()));
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    let mut args = vec!["--install", "--updated"];
    if !autostart {
        args.push("--no-autostart");
    }
    let spawn = |flags: u32| Command::new(path).args(&args).creation_flags(flags).spawn();
    spawn(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB)
        .or_else(|_| spawn(DETACHED_PROCESS))
        .map(|_| ())
        .map_err(|e| format!("Couldn't start the update: {e}"))
}

#[cfg(test)]
mod tests {
    use super::is_newer;
    #[test]
    fn versions() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("1.1", "1.0.9"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("v0.9.9", "1.0.0"));
        assert!(!is_newer("garbage", "1.0.0"));
    }
}
