#![windows_subsystem = "windows"]

slint::include_modules!();

use slint::{
    ComponentHandle, Image, PhysicalPosition, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

mod icon;
mod auth;
mod install;
mod log;
mod update;
mod win;

/// Set by the file watcher when Claude Code writes to its session logs.
static DIRTY: AtomicBool = AtomicBool::new(true);

const TICK: Duration = Duration::from_secs(30);
const MIN_GAP_ACTIVE: Duration = Duration::from_secs(60);
const OPEN_GAP: Duration = Duration::from_secs(30);
const INTERVALS_MIN: [u64; 3] = [10, 20, 60];
const ANIM: Duration = Duration::from_millis(700);

#[derive(Clone)]
struct Usage {
    five: f32,
    five_reset: i64,
    week: f32,
    week_reset: i64,
    plan: String,
}

enum FetchResult {
    Ok(Usage),
    Expired,
    Err(String),
}

// ---------- settings ----------

#[derive(Clone)]
struct Settings {
    style: u8,
    track: u8,
    palette: u8,
    warn: f32,
    crit: f32,
    n50: bool,
    n75: bool,
    n90: bool,
    nreset: bool,
    animate: bool,
    interval: u8,
    auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            style: 0,
            track: 0,
            palette: 0,
            warn: 70.0,
            crit: 90.0,
            n50: true,
            n75: true,
            n90: true,
            nreset: false,
            animate: true,
            interval: 1,
            auto_update: true,
        }
    }
}

impl Settings {
    fn path() -> PathBuf {
        PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
            .join("usage-tray")
            .join("settings.txt")
    }

    fn load() -> Self {
        let mut s = Settings::default();
        let Ok(txt) = std::fs::read_to_string(Self::path()) else {
            return s;
        };
        for line in txt.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let b = v == "1";
            match k {
                "style" => s.style = v.parse().unwrap_or(0).min(2),
                "track" => s.track = v.parse().unwrap_or(0).min(2),
                "palette" => s.palette = v.parse().unwrap_or(0).min(2),
                "warn" => s.warn = v.parse().unwrap_or(70.0),
                "crit" => s.crit = v.parse().unwrap_or(90.0),
                "n50" => s.n50 = b,
                "n75" => s.n75 = b,
                "n90" => s.n90 = b,
                "nreset" => s.nreset = b,
                "animate" => s.animate = b,
                "interval" => s.interval = v.parse().unwrap_or(1).min(2),
                "auto_update" => s.auto_update = b,
                _ => {}
            }
        }
        s
    }

    fn save(&self) {
        let p = Self::path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let b = |x: bool| x as u8;
        let txt = format!(
            "style={}\ntrack={}\npalette={}\nwarn={}\ncrit={}\nn50={}\nn75={}\nn90={}\nnreset={}\nanimate={}\ninterval={}\nauto_update={}\n",
            self.style,
            self.track,
            self.palette,
            self.warn,
            self.crit,
            b(self.n50),
            b(self.n75),
            b(self.n90),
            b(self.nreset),
            b(self.animate),
            self.interval,
            b(self.auto_update)
        );
        let _ = std::fs::write(p, txt);
    }

    fn look(&self) -> icon::Look {
        icon::Look {
            style: self.style,
            palette: self.palette,
            warn: self.warn,
            crit: self.crit,
        }
    }

    fn safety_gap(&self) -> Duration {
        Duration::from_secs(INTERVALS_MIN[self.interval as usize] * 60)
    }
}

// ---------- app state ----------

struct App {
    flyout: Flyout,
    settings_win: Option<SettingsWindow>,
    tray: TrayIcon,
    settings: Settings,
    usage: Option<Usage>,
    message: String,
    message_is_error: bool,
    last_fetch: Option<Instant>,
    last_ok: Option<Instant>,
    fetching: bool,
    notified: u8,
    had_first: bool,
    shown_at: Option<Instant>,
    hidden_at: Option<Instant>,
    focus_timer: Timer,
    flyout_styled: bool,
    click_at: Option<(i32, i32)>,
    update_status: String,
    update_busy: bool,
    update_ready: Option<PathBuf>,
    samples: Vec<(Instant, f32)>,
    _watcher: Option<notify::RecommendedWatcher>,
    icon_pct: Option<f32>,
    icon_light: bool,
    anim_timer: Timer,
    anim_from: f32,
    anim_to: f32,
    anim_t0: Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.borrow_mut().as_mut().map(f))
}

// ---------- time helpers ----------

fn now_s() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Parses "2026-12-05T20:59:59.569518+00:00" into unix seconds.
fn parse_ts(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let days = days_from_civil(n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let mut t = days * 86400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?;
    let tail = s.get(19..)?;
    if let Some(i) = tail.rfind(['+', '-']) {
        let sign = if tail.as_bytes()[i] == b'-' { -1 } else { 1 };
        let o = &tail[i + 1..];
        let oh: i64 = o.get(0..2)?.parse().ok()?;
        let om: i64 = o.get(3..5).and_then(|x| x.parse().ok()).unwrap_or(0);
        t -= sign * (oh * 3600 + om * 60);
    }
    Some(t)
}

fn fmt_left(secs: i64) -> String {
    if secs <= 0 {
        return "now".into();
    }
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{}m", m.max(1))
    }
}

// ---------- fetching ----------

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default())
}

fn fetch() -> FetchResult {
    let cred_path = home().join(".claude").join(".credentials.json");
    let Ok(raw) = std::fs::read_to_string(&cred_path) else {
        return FetchResult::Err(
            "Claude Code sign-in not found. Sign in to Claude Code first.".into(),
        );
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return FetchResult::Err("Couldn't read Claude Code credentials.".into());
    };
    let o = &v["claudeAiOauth"];
    let Some(token) = o["accessToken"].as_str() else {
        return FetchResult::Err("Claude Code sign-in not found.".into());
    };
    let mut token = token.to_string();
    if let Some(exp) = o["expiresAt"].as_i64() {
        if exp / 1000 < now_s() {
            match auth::refresh(&cred_path) {
                Ok(t) => token = t,
                Err(_) => return FetchResult::Expired,
            }
        }
    }
    let plan = o["subscriptionType"]
        .as_str()
        .map(capitalize)
        .unwrap_or_default();

    let resp = minreq::get("https://api.anthropic.com/api/oauth/usage")
        .with_header("Authorization", format!("Bearer {token}"))
        .with_header("anthropic-beta", "oauth-2025-04-20")
        .with_header("User-Agent", "usage-tray/0.1")
        .with_timeout(15)
        .send();
    let r = match resp {
        Ok(r) => r,
        Err(_) => return FetchResult::Err("Network error. Will retry.".into()),
    };
    match r.status_code {
        200 => {}
        401 | 403 => return FetchResult::Expired,
        c => return FetchResult::Err(format!("Anthropic returned HTTP {c}. Will retry.")),
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(r.as_str().unwrap_or("")) else {
        return FetchResult::Err("Unexpected response from Anthropic.".into());
    };
    let get = |k: &str| {
        (
            v[k]["utilization"].as_f64().unwrap_or(0.0) as f32,
            v[k]["resets_at"].as_str().and_then(parse_ts).unwrap_or(0),
        )
    };
    let (five, five_reset) = get("five_hour");
    let (week, week_reset) = get("seven_day");
    FetchResult::Ok(Usage {
        five,
        five_reset,
        week,
        week_reset,
        plan,
    })
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn start_fetch(a: &mut App) {
    if a.fetching {
        return;
    }
    a.fetching = true;
    a.last_fetch = Some(Instant::now());
    DIRTY.store(false, Ordering::Relaxed);
    std::thread::spawn(|| {
        let r = fetch();
        let _ = slint::invoke_from_event_loop(move || on_result(r));
    });
}

fn on_result(r: FetchResult) {
    with_app(|a| {
        a.fetching = false;
        match r {
            FetchResult::Ok(u) => {
                let s = &a.settings;
                let enabled = [(90u8, s.n90), (75, s.n75), (50, s.n50)];
                let lvl = enabled
                    .iter()
                    .find(|(t, on)| *on && u.five >= *t as f32)
                    .map(|x| x.0)
                    .unwrap_or(0);
                if lvl > a.notified && a.had_first {
                    toast(
                        &format!("{lvl}% of your 5-hour window used"),
                        &format!("Resets in {}.", fmt_left(u.five_reset - now_s())),
                    );
                }
                if s.nreset {
                    if let Some(prev) = &a.usage {
                        if prev.five >= 20.0 && u.five + 15.0 < prev.five {
                            toast(
                                "Your 5-hour window has reset",
                                &format!("You're back to {:.0}%.", u.five),
                            );
                        }
                    }
                }
                a.notified = lvl;
                a.had_first = true;
                record_sample(a, u.five);
                a.usage = Some(u);
                a.last_ok = Some(Instant::now());
                a.message.clear();
                a.message_is_error = false;
            }
            FetchResult::Expired => {
                a.message = "Sign-in expired. Open Claude Code once to refresh it.".into();
                a.message_is_error = true;
            }
            FetchResult::Err(e) => {
                a.message = e;
                a.message_is_error = true;
            }
        }
        apply(a);
    });
}

fn toast(title: &str, body: &str) {
    use tauri_winrt_notification::Toast;
    let _ = Toast::new(install::toast_app_id())
        .title(title)
        .text1(body)
        .show();
}

// ---------- rendering ----------

fn tracked(a: &App) -> Option<f32> {
    a.usage.as_ref().map(|u| match a.settings.track {
        1 => u.week,
        2 => u.five.max(u.week),
        _ => u.five,
    })
}

fn sync_theme(theme: &Theme<'_>, s: &Settings) {
    let pal = icon::palette_rgb(s.palette);
    let c = |v: [u8; 3]| slint::Color::from_rgb_u8(v[0], v[1], v[2]);
    theme.set_warn(s.warn);
    theme.set_crit(s.crit);
    theme.set_c_ok(c(pal[0]));
    theme.set_c_warn(c(pal[1]));
    theme.set_c_crit(c(pal[2]));
}

fn apply(a: &mut App) {
    let now = now_s();
    if let Some(u) = &a.usage {
        let f = &a.flyout;
        f.set_known(true);
        f.set_five(u.five);
        f.set_week(u.week);
        f.set_five_reset(fmt_left(u.five_reset - now).into());
        f.set_week_reset(fmt_left(u.week_reset - now).into());
        f.set_five_at(fmt_local(u.five_reset).into());
        f.set_week_at(fmt_local(u.week_reset).into());
        f.set_plan(u.plan.clone().into());
        let _ = a.tray.set_tooltip(Some(format!(
            "5h: {:.0}% · resets in {}\nWeek: {:.0}% · resets in {}",
            u.five,
            fmt_left(u.five_reset - now),
            u.week,
            fmt_left(u.week_reset - now)
        )));
    }
    if let Some(v) = tracked(a) {
        animate_icon(a, v);
    }
    let (msg, kind) = status_line(a, now);
    a.flyout.set_message(msg.into());
    a.flyout.set_message_kind(kind);
    a.flyout.set_loading(a.fetching);
    let upd = match a.last_ok {
        None if a.fetching => "Loading…".to_string(),
        None => "Not updated yet".to_string(),
        Some(t) => match t.elapsed().as_secs() {
            0..=59 => "Updated just now".into(),
            s => format!("Updated {}m ago", s / 60),
        },
    };
    a.flyout.set_updated(upd.into());
    update_previews(a);
}

fn tray_icon(pct: Option<f32>, light: bool, look: &icon::Look) -> Icon {
    let sz = win::small_icon_size();
    Icon::from_rgba(icon::render(sz, pct, light, look), sz as u32, sz as u32).unwrap()
}

/// Redraws the tray icon right away at its target value (used after settings change).
fn redraw_icon(a: &mut App) {
    a.anim_timer.stop();
    a.icon_light = win::light_taskbar();
    let v = tracked(a);
    a.icon_pct = v;
    let _ = a
        .tray
        .set_icon(Some(tray_icon(v, a.icon_light, &a.settings.look())));
}

/// Moves the tray gauge to `to`, animating from the value currently shown.
fn animate_icon(a: &mut App, to: f32) {
    let light = win::light_taskbar();
    let theme_changed = light != a.icon_light;
    a.icon_light = light;
    let look = a.settings.look();
    match a.icon_pct {
        Some(cur) if (cur - to).abs() < 0.5 => {
            if theme_changed {
                let _ = a.tray.set_icon(Some(tray_icon(Some(cur), light, &look)));
            }
            return;
        }
        Some(cur) if a.settings.animate => {
            a.anim_from = cur;
            a.anim_to = to;
            a.anim_t0 = Instant::now();
        }
        _ => {
            a.icon_pct = Some(to);
            let _ = a.tray.set_icon(Some(tray_icon(Some(to), light, &look)));
            return;
        }
    }
    a.anim_timer
        .start(TimerMode::Repeated, Duration::from_millis(33), || {
            with_app(|a| {
                let t = (a.anim_t0.elapsed().as_secs_f32() / ANIM.as_secs_f32()).min(1.0);
                let e = 1.0 - (1.0 - t).powi(3); // ease-out cubic
                let v = a.anim_from + (a.anim_to - a.anim_from) * e;
                a.icon_pct = Some(v);
                let _ = a
                    .tray
                    .set_icon(Some(tray_icon(Some(v), a.icon_light, &a.settings.look())));
                if t >= 1.0 {
                    a.anim_timer.stop();
                }
            });
        });
}

fn to_image(px: Vec<u8>, size: u32) -> Image {
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        &px, size, size,
    ))
}

fn app_icon_image(size: u32) -> Image {
    to_image(icon::app_icon(size as usize), size)
}

fn update_previews(a: &App) {
    let Some(sw) = &a.settings_win else { return };
    sw.set_update_status(a.update_status.clone().into());
    sw.set_update_busy(a.update_busy);
    let look = a.settings.look();
    let v = tracked(a).or(Some(64.0));
    let big = (80.0 * sw.window().scale_factor()).round() as u32;
    sw.set_preview_big(to_image(icon::render(big as usize, v, false, &look), big));
    let small = win::small_icon_size() as u32;
    sw.set_preview_small(to_image(
        icon::render(small as usize, v, false, &look),
        small,
    ));
    let what = ["5-hour", "weekly", "highest"][a.settings.track as usize];
    let cap = match tracked(a) {
        Some(x) => format!("Tray shows {what} usage: {x:.0}%"),
        None => "Waiting for usage data…".into(),
    };
    sw.set_preview_caption(cap.into());
}

// ---------- settings window ----------

fn open_settings() {
    with_app(|a| {
        if a.settings_win.is_none() {
            let sw = SettingsWindow::new().unwrap();
            let s = &a.settings;
            sw.set_style(s.style as i32);
            sw.set_track(s.track as i32);
            sw.set_palette(s.palette as i32);
            sw.set_warn(s.warn);
            sw.set_crit(s.crit);
            sw.set_n50(s.n50);
            sw.set_n75(s.n75);
            sw.set_n90(s.n90);
            sw.set_nreset(s.nreset);
            sw.set_animate_icon(s.animate);
            sw.set_interval(s.interval as i32);
            sw.set_autostart(win::autostart_enabled());
            sw.set_app_icon(app_icon_image(64));
            sw.set_version(install::VERSION.into());
            sw.set_auto_update(s.auto_update);
            sw.on_check_updates(|| {
                with_app(|a| start_update_check(a, true));
            });
            sync_theme(&sw.global::<Theme>(), s);
            sw.on_changed(settings_changed);
            sw.window().on_close_requested(|| {
                // Free the window entirely once closed.
                let _ = slint::invoke_from_event_loop(|| {
                    with_app(|a| a.settings_win = None);
                });
                slint::CloseRequestResponse::HideWindow
            });
            a.settings_win = Some(sw);
        }
        if a.flyout.window().is_visible() {
            hide_flyout(a);
        }
        let sw = a.settings_win.as_ref().unwrap();
        let first_show = !sw.window().is_visible();
        sw.show().ok();
        if first_show {
            let (l, t, r, b) = win::work_area();
            let sz = sw.window().size();
            let x = l + ((r - l) - sz.width as i32).max(0) / 2;
            let y = t + ((b - t) - sz.height as i32).max(0) / 2;
            sw.window().set_position(PhysicalPosition::new(x, y));
        }
        if let Some(h) = win::hwnd(sw.window()) {
            win::focus(h);
        }
        update_previews(a);
    });
}

fn settings_changed() {
    with_app(|a| {
        let Some(sw) = &a.settings_win else { return };
        let mut s = a.settings.clone();
        s.style = sw.get_style().clamp(0, 2) as u8;
        s.track = sw.get_track().clamp(0, 2) as u8;
        s.palette = sw.get_palette().clamp(0, 2) as u8;
        s.warn = sw.get_warn();
        s.crit = sw.get_crit();
        if s.crit <= s.warn {
            s.crit = (s.warn + 5.0).min(100.0);
            s.warn = s.warn.min(s.crit - 5.0);
            sw.set_crit(s.crit);
            sw.set_warn(s.warn);
        }
        s.n50 = sw.get_n50();
        s.n75 = sw.get_n75();
        s.n90 = sw.get_n90();
        s.nreset = sw.get_nreset();
        s.animate = sw.get_animate_icon();
        s.interval = sw.get_interval().clamp(0, 2) as u8;
        s.auto_update = sw.get_auto_update();
        let want_auto = sw.get_autostart();
        if want_auto != win::autostart_enabled() {
            win::set_autostart(want_auto);
        }
        s.save();
        sync_theme(&sw.global::<Theme>(), &s);
        sync_theme(&a.flyout.global::<Theme>(), &s);
        a.settings = s;
        redraw_icon(a);
        update_previews(a);
    });
}

// ---------- flyout ----------

fn show_flyout(a: &mut App) {
    a.flyout.set_open(false);
    a.flyout.show().ok();
    let w = a.flyout.window();
    if let Some(h) = win::hwnd(w) {
        if !a.flyout_styled {
            win::make_tool_window(h);
            win::round_corners(h);
            a.flyout_styled = true;
        }
        position_flyout(a);
        win::focus(h);
    }
    a.shown_at = Some(Instant::now());
    // Fade/slide the content in on the next frame.
    Timer::single_shot(Duration::from_millis(16), || {
        with_app(|a| {
            // The window may only exist now (first show before the event loop ran).
            if !a.flyout_styled {
                if let Some(h) = win::hwnd(a.flyout.window()) {
                    win::make_tool_window(h);
                    win::round_corners(h);
                    a.flyout_styled = true;
                }
            }
            position_flyout(a);
            a.flyout.set_open(true);
        });
    });
    let gap = a.last_fetch.map(|t| t.elapsed()).unwrap_or(Duration::MAX);
    if gap >= OPEN_GAP {
        start_fetch(a);
    }
    apply(a);
    a.focus_timer
        .start(TimerMode::Repeated, Duration::from_millis(250), || {
            with_app(|a| {
                let Some(h) = win::hwnd(a.flyout.window()) else {
                    return;
                };
                let settled = a
                    .shown_at
                    .is_some_and(|t| t.elapsed() > Duration::from_millis(400));
                if settled && !win::is_foreground(h) {
                    hide_flyout(a);
                }
            });
        });
}

/// Places the panel next to the tray icon, on whichever edge the taskbar is.
fn position_flyout(a: &App) {
    let w = a.flyout.window();
    let sf = w.scale_factor();
    // Use the designed size: the real size can still be 0 right after the first show().
    let sz = slint::LogicalSize::new(360.0, 356.0).to_physical(sf);
    let (l, t, r, b) = win::work_area();
    let (fw, fh) = (sz.width as i32, sz.height as i32);
    let m = (12.0 * sf) as i32;
    let (px, py) = a.click_at.unwrap_or((r, b));
    // Taskbar edge = side of the work area the click was outside of.
    let (x, y) = if py >= b {
        ((px - fw / 2).clamp(l + m, r - fw - m), b - fh - m)
    } else if py < t {
        ((px - fw / 2).clamp(l + m, r - fw - m), t + m)
    } else if px >= r {
        (r - fw - m, (py - fh / 2).clamp(t + m, b - fh - m))
    } else if px < l {
        (l + m, (py - fh / 2).clamp(t + m, b - fh - m))
    } else {
        (r - fw - m, b - fh - m)
    };
    // Keep it tucked toward the corner on wide screens, like system flyouts.
    let x = if py >= b || py < t {
        x.max(r - fw - m - (r - l) / 4).min(r - fw - m)
    } else {
        x
    };
    w.set_position(PhysicalPosition::new(x, y));
}

fn hide_flyout(a: &mut App) {
    a.focus_timer.stop();
    a.flyout.hide().ok();
    a.hidden_at = Some(Instant::now());
}

fn toggle_flyout() {
    with_app(|a| {
        if a.flyout.window().is_visible() {
            hide_flyout(a);
        } else if a
            .hidden_at
            .is_none_or(|t| t.elapsed() > Duration::from_millis(300))
        {
            // Clicking the tray icon steals focus and auto-hides first; don't reopen then.
            show_flyout(a);
        }
    });
}

fn tick() {
    with_app(|a| {
        if win::is_locked() {
            return;
        }
        let gap = a.last_fetch.map(|t| t.elapsed()).unwrap_or(Duration::MAX);
        let dirty = DIRTY.load(Ordering::Relaxed);
        if (dirty && gap >= MIN_GAP_ACTIVE) || gap >= a.settings.safety_gap() {
            start_fetch(a);
        }
        if a.usage.is_some() {
            apply(a);
        }
    });
}

fn start_watcher() -> Option<notify::RecommendedWatcher> {
    use notify::{RecursiveMode, Watcher};
    let dir = home().join(".claude").join("projects");
    let mut w = notify::recommended_watcher(|res: notify::Result<notify::Event>| {
        if res.is_ok() {
            DIRTY.store(true, Ordering::Relaxed);
        }
    })
    .ok()?;
    w.watch(&dir, RecursiveMode::Recursive).ok()?;
    Some(w)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--preview" {
        icon::dump_preview(&args[2]);
        return;
    }
    if args.len() == 3 && args[1] == "--write-ico" {
        let _ = std::fs::write(&args[2], icon::app_ico_bytes());
        return;
    }
    let open_settings_now = args.iter().any(|a| a == "--settings");
    let has = |f: &str| args.iter().any(|a| a == f);

    log::line(format!(
        "start: {} {:?}",
        std::env::current_exe()
            .map(|e| e.display().to_string())
            .unwrap_or_default(),
        &args[1..]
    ));
    // Integrity check for the "install folder vanished" case seen once in testing.
    if win::reg_key_exists(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\UsageTray")
        && !install::is_installed()
    {
        log::line(format!(
            "WARNING: Installed apps entry exists but {} is missing",
            install::installed_exe().display()
        ));
    }

    if has("--uninstall") {
        let quiet = has("--quiet");
        if quiet
            || win::ask(
                "Uninstall Usage Tray",
                "Remove Usage Tray and its settings from this PC?",
            )
        {
            install::uninstall();
            if !quiet {
                win::info("Usage Tray", "Usage Tray has been removed.");
            }
        }
        return;
    }

    // Silent install for scripted deployment: usage-tray.exe --install [--no-autostart]
    if has("--install") {
        let ok = install::install(!has("--no-autostart")).is_ok();
        if ok && !has("--no-launch") {
            install::launch_installed(if has("--updated") {
                &["--just-updated"]
            } else {
                &[]
            });
        }
        std::process::exit(if ok { 0 } else { 1 });
    }

    // Launched from a download (not the installed copy): offer to install or update.
    if !install::running_from_install_dir() && !has("--portable") {
        if run_installer() {
            return;
        }
    }

    win::set_app_id(install::APP_ID);

    // Single instance: a second launch asks the running one to open Settings.
    if !win::claim_single_instance() {
        win::signal_open_settings();
        return;
    }
    win::listen_open_settings(|| {
        let _ = slint::invoke_from_event_loop(open_settings);
    });
    // The installer/uninstaller asks us to exit before replacing or removing files.
    win::listen_quit(|| {
        log::line("quit requested by another process");
        let _ = slint::invoke_from_event_loop(|| {
            let _ = slint::quit_event_loop();
        });
    });

    let settings = Settings::load();
    let flyout = Flyout::new().unwrap();
    sync_theme(&flyout.global::<Theme>(), &settings);

    flyout.on_refresh(|| {
        with_app(|a| {
            a.fetching = false;
            start_fetch(a);
            apply(a);
        });
    });
    flyout.on_open_settings(open_settings);
    flyout.on_quit(|| {
        let _ = slint::quit_event_loop();
    });

    let menu = Menu::new();
    let refresh = MenuItem::with_id("refresh", "Refresh now", true, None);
    let settings_item = MenuItem::with_id("settings", "Settings…", true, None);
    let quit = MenuItem::with_id("quit", "Quit", true, None);
    menu.append_items(&[
        &refresh,
        &settings_item,
        &PredefinedMenuItem::separator(),
        &quit,
    ])
    .unwrap();

    let tray = TrayIconBuilder::new()
        .with_icon(tray_icon(None, win::light_taskbar(), &settings.look()))
        .with_tooltip("Claude usage: loading…")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .unwrap();

    TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            position,
            ..
        } = e
        {
            let at = (position.x as i32, position.y as i32);
            let _ = slint::invoke_from_event_loop(move || {
                with_app(|a| a.click_at = Some(at));
                toggle_flyout();
            });
        }
    }));
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(|e: MenuEvent| {
        let id = e.id.0.clone();
        let _ = slint::invoke_from_event_loop(move || match id.as_str() {
            "refresh" => {
                with_app(start_fetch);
            }
            "settings" => open_settings(),
            "quit" => {
                let _ = slint::quit_event_loop();
            }
            _ => {}
        });
    })));

    APP.with(|cell| {
        *cell.borrow_mut() = Some(App {
            flyout,
            settings_win: None,
            tray,
            settings,
            usage: None,
            message: String::new(),
            message_is_error: false,
            last_fetch: None,
            last_ok: None,
            fetching: false,
            notified: 0,
            had_first: false,
            shown_at: None,
            hidden_at: None,
            focus_timer: Timer::default(),
            flyout_styled: false,
            click_at: None,
            update_status: String::new(),
            update_busy: false,
            update_ready: None,
            samples: Vec::new(),
            _watcher: start_watcher(),
            icon_pct: None,
            icon_light: win::light_taskbar(),
            anim_timer: Timer::default(),
            anim_from: 0.0,
            anim_to: 0.0,
            anim_t0: Instant::now(),
        })
    });

    with_app(|a| {
        start_fetch(a);
        apply(a);
    });
    if open_settings_now {
        open_settings();
    }
    // Development aid: keep the panel open (no auto-hide) to review its design.
    if has("--panel-preview") {
        with_app(|a| {
            show_flyout(a);
            a.focus_timer.stop();
        });
    }

    // Windows writes the icon's registry entry shortly after it's added; retry briefly.
    std::thread::spawn(|| {
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(500));
            if win::promote_tray_icon() {
                break;
            }
        }
    });

    let timer = Timer::default();
    timer.start(TimerMode::Repeated, TICK, tick);

    let started = Instant::now();
    let last_check = RefCell::new(None);
    let update_timer = Timer::default();
    update_timer.start(TimerMode::Repeated, Duration::from_secs(60), move || {
        update_tick(started, &mut last_check.borrow_mut());
    });
    if has("--just-updated") {
        toast(
            &format!("Usage Tray updated to {}", install::VERSION),
            "You're on the latest version.",
        );
        with_app(|a| a.update_status = format!("Updated to {}.", install::VERSION));
    }

    slint::run_event_loop_until_quit().unwrap();
    log::line("exit");
}

/// Shows the install/update window. Returns true if the app should exit afterwards
/// (installed and handed over to the installed copy, or the window was closed);
/// false to keep running from where it is (portable).
fn run_installer() -> bool {
    use std::cell::Cell;
    use std::rc::Rc;
    let win_ = InstallWindow::new().unwrap();
    win_.set_app_icon(app_icon_image(64));
    let logo = (84.0 * 2.0) as u32;
    win_.set_logo(app_icon_image(logo));
    win_.set_updating(install::is_installed());
    win_.set_version(install::VERSION.into());
    win_.set_start_with_windows(!install::is_installed() || win::autostart_enabled());

    let portable = Rc::new(Cell::new(false));
    let w = win_.as_weak();
    win_.on_install(move || {
        let Some(iw) = w.upgrade() else { return };
        iw.set_busy(true);
        iw.set_status("".into());
        let start = iw.get_start_with_windows();
        let w2 = iw.as_weak();
        // Copying can block briefly while an old copy exits; keep the UI responsive.
        std::thread::spawn(move || {
            let r = install::install(start);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(iw) = w2.upgrade() else { return };
                match r {
                    Ok(_) => {
                        install::launch_installed(&[]);
                        let _ = iw.hide();
                        let _ = slint::quit_event_loop();
                    }
                    Err(e) => {
                        iw.set_busy(false);
                        iw.set_status(e.into());
                    }
                }
            });
        });
    });
    let p = portable.clone();
    let w = win_.as_weak();
    win_.on_run_portable(move || {
        p.set(true);
        if let Some(iw) = w.upgrade() {
            let _ = iw.hide();
        }
        let _ = slint::quit_event_loop();
    });
    win_.show().unwrap();
    slint::run_event_loop().unwrap();
    !portable.get()
}

// ---------- automatic updates ----------

const UPDATE_FIRST: Duration = Duration::from_secs(120);
const UPDATE_EVERY: Duration = Duration::from_secs(6 * 3600);

fn set_update_status(a: &mut App, msg: impl Into<String>) {
    a.update_status = msg.into();
    update_previews(a);
}

/// Checks GitHub for a newer release. `manual` = the user clicked "Check for updates":
/// then it also installs right away, regardless of the automatic setting.
fn start_update_check(a: &mut App, manual: bool) {
    if a.update_busy {
        return;
    }
    if !install::running_from_install_dir() {
        set_update_status(a, "Updates work once Usage Tray is installed.");
        return;
    }
    if let Some(p) = a.update_ready.clone() {
        if manual {
            apply_update(a, &p);
        }
        return;
    }
    a.update_busy = true;
    set_update_status(a, "Checking for updates…");
    let install_now = manual || a.settings.auto_update;
    std::thread::spawn(move || {
        let result = update::check().and_then(|rel| match rel {
            None => Ok(None),
            Some(r) if install_now => update::download(&r).map(|p| Some((r.version, Some(p)))),
            Some(r) => Ok(Some((r.version, None))),
        });
        let _ = slint::invoke_from_event_loop(move || {
            with_app(|a| {
                a.update_busy = false;
                match result {
                    Ok(None) => set_update_status(a, "You're up to date."),
                    Ok(Some((v, None))) => set_update_status(
                        a,
                        format!("Version {v} is available. Click Check for updates to install."),
                    ),
                    Ok(Some((v, Some(p)))) => {
                        set_update_status(a, format!("Installing version {v}…"));
                        a.update_ready = Some(p.clone());
                        apply_update(a, &p);
                    }
                    Err(e) => set_update_status(a, e),
                }
            });
        });
    });
}

fn apply_update(a: &mut App, path: &PathBuf) {
    // Don't yank the panel away while someone is reading it; retry on the next tick.
    if a.flyout.window().is_visible() {
        return;
    }
    if let Err(e) = update::apply(path, win::autostart_enabled()) {
        a.update_ready = None;
        set_update_status(a, e);
    }
    // On success the new version asks this instance to quit.
}

fn update_tick(started: Instant, last: &mut Option<Instant>) {
    let due = match last {
        None => started.elapsed() >= UPDATE_FIRST,
        Some(t) => t.elapsed() >= UPDATE_EVERY,
    };
    with_app(|a| {
        if let Some(p) = a.update_ready.clone() {
            apply_update(a, &p);
            return;
        }
        if due && !win::is_locked() {
            *last = Some(Instant::now());
            start_update_check(a, false);
        }
    });
}

// ---------- panel helpers ----------

const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

/// "Today 4:30 PM", "Tomorrow 9:00 AM" or "Sat 9:00 AM" in local time.
fn fmt_local(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    let off = win::local_offset_secs();
    let local = ts + off;
    let today = (now_s() + off).div_euclid(86400);
    let day = local.div_euclid(86400);
    let secs = local.rem_euclid(86400);
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    let (h12, ampm) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    let when = match day - today {
        0 => "Today".to_string(),
        1 => "Tomorrow".to_string(),
        _ => WEEKDAYS[day.rem_euclid(7) as usize].to_string(),
    };
    format!("{when} {h12}:{m:02} {ampm}")
}

/// Keeps recent 5-hour readings (last hour) to estimate how fast usage is climbing.
fn record_sample(a: &mut App, five: f32) {
    if a.samples.last().is_some_and(|&(_, v)| five + 1.0 < v) {
        a.samples.clear(); // window reset
    }
    a.samples.push((Instant::now(), five));
    a.samples
        .retain(|(t, _)| t.elapsed() <= Duration::from_secs(3600));
}

/// Minutes until the 5-hour limit at the recent rate, if usage is climbing.
fn minutes_to_limit(a: &App, five: f32) -> Option<f32> {
    let &(t0, v0) = a.samples.first()?;
    let mins = t0.elapsed().as_secs_f32() / 60.0;
    if mins < 5.0 || five - v0 < 2.0 {
        return None;
    }
    let rate = (five - v0) / mins; // % per minute
    Some((100.0 - five) / rate)
}

/// The line under the gauges: errors first, then warnings, then something useful.
fn status_line(a: &App, now: i64) -> (String, i32) {
    if !a.message.is_empty() {
        return (a.message.clone(), if a.message_is_error { 2 } else { 1 });
    }
    let Some(u) = &a.usage else {
        return ("Getting your usage from Anthropic…".into(), 0);
    };
    let left = u.five_reset - now;
    if u.five >= 100.0 {
        return (
            format!("5-hour limit reached. Back in {}.", fmt_left(left)),
            2,
        );
    }
    if u.week >= 100.0 {
        return (
            format!("Weekly limit reached. Resets {}.", fmt_local(u.week_reset)),
            2,
        );
    }
    if let Some(m) = minutes_to_limit(a, u.five) {
        if (m * 60.0) < left as f32 {
            let secs = (m * 60.0) as i64;
            return (
                format!(
                    "At this pace you'll hit the 5-hour limit in about {}.",
                    fmt_left(secs)
                ),
                1,
            );
        }
    }
    if u.five >= a.settings.crit {
        return (
            "Almost at the 5-hour limit. Sonnet or Haiku will make it last longer.".into(),
            1,
        );
    }
    if u.week >= a.settings.crit {
        return (
            format!(
                "Weekly limit is nearly used up. It resets {}.",
                fmt_local(u.week_reset)
            ),
            1,
        );
    }
    if u.five < 1.0 {
        return ("Fresh 5-hour window. Nothing used yet.".into(), 0);
    }
    (
        format!(
            "{:.0}% of your weekly limit left.",
            (100.0 - u.week).max(0.0)
        ),
        0,
    )
}
