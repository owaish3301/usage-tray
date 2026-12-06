//! Renews Claude Code's sign-in token when it has expired.
//!
//! Claude Code renews the token only while it runs. When Usage Tray finds it
//! expired, it renews it with the stored refresh token and writes the new pair
//! back to the same file, so Claude Code keeps working with it too.

use std::path::Path;

const TOKEN_URL: &str = "https://console.anthropic.com/v1/oauth/token";
const CLIENT_ID: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Returns a valid access token, renewing it if needed.
pub fn refresh(path: &Path) -> Result<String, String> {
    // Re-read right before renewing: Claude Code may have just done it.
    let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut v: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let o = &v["claudeAiOauth"];
    if o["expiresAt"].as_i64().unwrap_or(0) > now_ms() + 60_000 {
        if let Some(t) = o["accessToken"].as_str() {
            return Ok(t.to_string());
        }
    }
    let rt = o["refreshToken"]
        .as_str()
        .ok_or("no refresh token")?
        .to_string();

    let body = serde_json::json!({
        "grant_type": "refresh_token",
        "refresh_token": rt,
        "client_id": CLIENT_ID,
    })
    .to_string();
    let r = minreq::post(TOKEN_URL)
        .with_header("Content-Type", "application/json")
        .with_header("User-Agent", concat!("usage-tray/", env!("CARGO_PKG_VERSION")))
        .with_body(body)
        .with_timeout(20)
        .send()
        .map_err(|e| format!("network: {e}"))?;
    if r.status_code != 200 {
        let msg = format!("token refresh failed: HTTP {}", r.status_code);
        crate::log::line(&msg);
        return Err(msg);
    }
    let t: serde_json::Value =
        serde_json::from_str(r.as_str().unwrap_or("")).map_err(|_| "bad token response")?;
    let access = t["access_token"].as_str().ok_or("no access_token")?.to_string();
    let expires_in = t["expires_in"].as_i64().unwrap_or(3600);

    let o = &mut v["claudeAiOauth"];
    o["accessToken"] = access.clone().into();
    if let Some(new_rt) = t["refresh_token"].as_str() {
        o["refreshToken"] = new_rt.into();
    }
    o["expiresAt"] = (now_ms() + expires_in * 1000).into();

    // Write to a temp file, then swap it in, so a crash never leaves a half-written file.
    let tmp = path.with_extension("json.usage-tray.tmp");
    std::fs::write(&tmp, serde_json::to_string(&v).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    crate::log::line(format!("sign-in token renewed (valid {} min)", expires_in / 60));
    Ok(access)
}
