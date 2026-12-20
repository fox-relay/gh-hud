use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::Block;
use ratatui::Frame;

const FG: Color = Color::Rgb(228, 231, 237);
const SILVER: Color = Color::Rgb(166, 172, 182);
const DIM: Color = Color::Rgb(104, 110, 122);
const RULE: Color = Color::Rgb(48, 53, 64);
const CHROME: Color = Color::Rgb(82, 88, 100);
const OK_GREEN: Color = Color::Rgb(142, 192, 156);
const ERR_RED: Color = Color::Rgb(235, 87, 87);

const RELAUNCH_FADE_SECS: f64 = 0.70;
const ERROR_HOLD_SECS: f64 = 1.25;

pub struct UpdateConfig<'a> {
    pub binary_name: &'a str,
    pub current_version: &'a str,
    pub default_repo: &'a str,
    pub accent: Color,
    pub bg: Color,
    pub interactive: bool,
}

enum WorkerEvent {
    TotalBytes(Option<u64>),
    Verifying,
    Installing,
    Installed,
    Failed(String),
}

enum UiStage {
    Downloading,
    Verifying,
    Installing,
    Relaunching(Instant),
    Failed(String, Instant),
}

/// Automatic startup check used by all three HUDs.
/// Silent if already up-to-date, offline, or disabled via `HUD_NO_UPDATE=1`.
/// If a newer release exists, renders the update TUI, installs it, and `exec()`s into the new binary.
pub fn auto_update_if_needed(cfg: &UpdateConfig<'_>) {
    if env::var("HUD_UPDATED").as_deref() == Ok("1")
        || env::var("HUD_NO_UPDATE").as_deref() == Ok("1")
    {
        return;
    }

    let repo = resolve_repo(cfg.default_repo);
    let Some(latest_tag) = check_latest_tag(&repo) else {
        return;
    };

    if !is_newer(&latest_tag, cfg.current_version) {
        return;
    }

    let Ok(exe_raw) = env::current_exe() else {
        return;
    };
    let exe = fs::canonicalize(&exe_raw).unwrap_or(exe_raw);

    if run_update_tui(cfg, &repo, &latest_tag, &exe) {
        relaunch(&exe);
    }
}

/// Explicit manual trigger (e.g. `ci update`): prints status if already current,
/// or launches the exact same animated TUI updater if a newer version exists.
pub fn manual_update(cfg: &UpdateConfig<'_>) -> Result<(), String> {
    let repo = resolve_repo(cfg.default_repo);
    println!("Checking github.com/{repo} for newer {}...", cfg.binary_name);

    let Some(latest_tag) = check_latest_tag(&repo) else {
        return Err("could not resolve latest release tag (check network & repo releases)".into());
    };

    if !is_newer(&latest_tag, cfg.current_version) {
        println!(
            "{} is already up to date (v{}, latest {}).",
            cfg.binary_name, cfg.current_version, latest_tag
        );
        return Ok(());
    }

    let exe_raw = env::current_exe().map_err(|e| format!("cannot locate executable: {e}"))?;
    let exe = fs::canonicalize(&exe_raw).unwrap_or(exe_raw);

    if run_update_tui(cfg, &repo, &latest_tag, &exe) {
        println!(
            "Updated {} to {} ({}).",
            cfg.binary_name,
            latest_tag,
            exe.display()
        );
        Ok(())
    } else {
        Err("update skipped or failed".into())
    }
}

fn resolve_repo(default_repo: &str) -> String {
    env::var("HUD_REPO")
        .or_else(|_| env::var("CI_REPO"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_repo.to_string())
}

/// Resolves the latest GitHub release tag via HTTP redirect (no API rate limit).
fn check_latest_tag(repo: &str) -> Option<String> {
    let url = format!("https://github.com/{repo}/releases/latest");
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "-o",
            "/dev/null",
            "-w",
            "%{url_effective}",
            "--connect-timeout",
            "2",
            "--max-time",
            "4",
            &url,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;

    if !out.status.success() {
        return None;
    }

    let final_url = String::from_utf8_lossy(&out.stdout);
    let marker = "/releases/tag/";
    let idx = final_url.find(marker)?;
    let tail = &final_url[idx + marker.len()..];
    let tag = tail
        .split(['?', '#', '/'])
        .next()?
        .trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

fn parse_semver(s: &str) -> Option<(u64, u64, u64)> {
    let clean = s
        .trim()
        .trim_start_matches('v')
        .trim_start_matches('V')
        .split(['-', '+'])
        .next()?;
    let mut parts = clean.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

fn is_newer(remote_tag: &str, current: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn run_update_tui(cfg: &UpdateConfig<'_>, repo: &str, latest_tag: &str, exe: &Path) -> bool {
    let tmp_path = env::temp_dir().join(format!(
        ".{}-update-{}.tmp",
        cfg.binary_name,
        std::process::id()
    ));

    let (tx, rx) = mpsc::channel::<WorkerEvent>();
    let asset_url = format!(
        "https://github.com/{repo}/releases/download/{latest_tag}/{}",
        cfg.binary_name
    );
    let sums_url = format!("https://github.com/{repo}/releases/download/{latest_tag}/SHA256SUMS");
    let bin_name = cfg.binary_name.to_string();
    let tmp_bg = tmp_path.clone();
    let exe_bg = exe.to_path_buf();

    thread::spawn(move || {
        let total = fetch_content_length(&asset_url);
        let _ = tx.send(WorkerEvent::TotalBytes(total));

        if let Err(e) = download_file(&asset_url, &tmp_bg) {
            let _ = fs::remove_file(&tmp_bg);
            let _ = tx.send(WorkerEvent::Failed(e));
            return;
        }

        let _ = tx.send(WorkerEvent::Verifying);
        if let Err(e) = verify_binary(&tmp_bg, &sums_url, &bin_name) {
            let _ = fs::remove_file(&tmp_bg);
            let _ = tx.send(WorkerEvent::Failed(e));
            return;
        }

        let _ = tx.send(WorkerEvent::Installing);
        match install_binary(&tmp_bg, &exe_bg, &bin_name) {
            Ok(()) => {
                let _ = fs::remove_file(&tmp_bg);
                let _ = tx.send(WorkerEvent::Installed);
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp_bg);
                let _ = tx.send(WorkerEvent::Failed(e));
            }
        }
    });

    let mut terminal = ratatui::init();
    let mut stage = UiStage::Downloading;
    let mut total_bytes: Option<u64> = None;
    let mut downloaded_bytes: u64 = 0;
    let mut speed_bps: f64 = 0.0;
    let mut last_sample = Instant::now();
    let mut last_bytes: u64 = 0;
    let mut tick: usize = 0;
    let mut installed = false;
    let frame_step = Duration::from_millis(33);

    loop {
        tick = tick.wrapping_add(1);

        // Drain worker state updates
        loop {
            match rx.try_recv() {
                Ok(WorkerEvent::TotalBytes(t)) => total_bytes = t,
                Ok(WorkerEvent::Verifying) => {
                    if let Some(t) = total_bytes {
                        downloaded_bytes = t;
                    }
                    stage = UiStage::Verifying;
                }
                Ok(WorkerEvent::Installing) => stage = UiStage::Installing,
                Ok(WorkerEvent::Installed) => {
                    installed = true;
                    stage = UiStage::Relaunching(Instant::now());
                }
                Ok(WorkerEvent::Failed(msg)) => {
                    stage = UiStage::Failed(msg, Instant::now());
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if matches!(stage, UiStage::Downloading | UiStage::Verifying | UiStage::Installing) {
                        stage = UiStage::Failed("update worker interrupted".into(), Instant::now());
                    }
                    break;
                }
            }
        }

        // Poll downloaded file size & compute transfer speed
        if matches!(stage, UiStage::Downloading) {
            if let Ok(meta) = fs::metadata(&tmp_path) {
                downloaded_bytes = meta.len();
            }
            let dt = last_sample.elapsed().as_secs_f64();
            if dt >= 0.25 {
                let delta = downloaded_bytes.saturating_sub(last_bytes);
                speed_bps = delta as f64 / dt;
                last_bytes = downloaded_bytes;
                last_sample = Instant::now();
            }
        }

        // Finish hold/fade windows
        match &stage {
            UiStage::Relaunching(started) if started.elapsed().as_secs_f64() >= RELAUNCH_FADE_SECS => {
                break;
            }
            UiStage::Failed(_, started) if started.elapsed().as_secs_f64() >= ERROR_HOLD_SECS => {
                break;
            }
            _ => {}
        }

        let _ = terminal.draw(|frame| {
            render_update_screen(
                frame,
                cfg,
                repo,
                latest_tag,
                &stage,
                downloaded_bytes,
                total_bytes,
                speed_bps,
                tick,
            );
        });

        // Read-only ttyd safe (never exits on stdin errors)
        match event::poll(frame_step) {
            Ok(true) => {
                if let Ok(Event::Key(key)) = event::read() {
                    if key.kind == KeyEventKind::Press && cfg.interactive {
                        let ctrl_c = key.code == KeyCode::Char('c')
                            && key.modifiers.contains(KeyModifiers::CONTROL);
                        if ctrl_c || matches!(key.code, KeyCode::Esc) {
                            installed = false;
                            break;
                        }
                    }
                }
            }
            Ok(false) => {}
            Err(_) => thread::sleep(frame_step),
        }
    }

    ratatui::restore();
    installed
}

fn fetch_content_length(url: &str) -> Option<u64> {
    let out = Command::new("curl")
        .args(["-fsSLI", "--connect-timeout", "2", "--max-time", "5", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut len = None;
    for line in text.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                if let Ok(n) = v.trim().parse::<u64>() {
                    if n > 0 {
                        len = Some(n);
                    }
                }
            }
        }
    }
    len
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    let _ = fs::remove_file(dest);
    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--connect-timeout",
            "5",
            "--max-time",
            "45",
            url,
            "-o",
        ])
        .arg(dest)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("curl failed: {e}"))?;

    if status.success() && dest.exists() {
        Ok(())
    } else {
        Err("download failed".into())
    }
}

fn verify_binary(path: &Path, sums_url: &str, asset_name: &str) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| format!("stat failed: {e}"))?;
    if meta.len() < 65_536 {
        return Err("downloaded binary unexpectedly small".into());
    }
    let bytes = fs::read(path).map_err(|e| format!("read failed: {e}"))?;
    if bytes.len() < 4 || &bytes[..4] != b"\x7fELF" {
        return Err("invalid ELF binary header".into());
    }

    // Optional SHA256SUMS verification when published alongside release assets
    if let Ok(out) = Command::new("curl")
        .args(["-fsSL", "--connect-timeout", "2", "--max-time", "5", sums_url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        if out.status.success() {
            let sums_text = String::from_utf8_lossy(&out.stdout);
            let expected = sums_text.lines().find_map(|line| {
                let mut parts = line.split_whitespace();
                let hash = parts.next()?;
                let name = parts.next()?.trim_start_matches("./");
                (name == asset_name).then(|| hash.to_ascii_lowercase())
            });
            if let Some(exp_hash) = expected {
                if let Ok(sum_out) = Command::new("sha256sum")
                    .arg(path)
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                {
                    if sum_out.status.success() {
                        let actual = String::from_utf8_lossy(&sum_out.stdout)
                            .split_whitespace()
                            .next()
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if !actual.is_empty() && actual != exp_hash {
                            return Err("SHA256 checksum mismatch".into());
                        }
                    }
                }
            }
        }
    }

    Ok(())
}

/// Atomically replaces the running binary without hitting Linux ETXTBSY ("Text file busy").
/// Falls back to non-interactive `sudo -n install` for root-owned `/usr/local/*` runner paths.
fn install_binary(tmp_path: &Path, exe: &Path, bin_name: &str) -> Result<(), String> {
    fs::set_permissions(tmp_path, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod failed: {e}"))?;

    if let Some(parent) = exe.parent() {
        let staged = parent.join(format!(".{bin_name}-staged-{}", std::process::id()));
        if fs::copy(tmp_path, &staged).is_ok() {
            let _ = fs::set_permissions(&staged, fs::Permissions::from_mode(0o755));
            if fs::rename(&staged, exe).is_ok() {
                return Ok(());
            }
            let _ = fs::remove_file(&staged);
        }
    }

    // Fallback for root-owned runner paths like /usr/local/libexec/rom-hud
    let sudo_ok = Command::new("sudo")
        .args(["-n", "install", "-m", "0755"])
        .arg(tmp_path)
        .arg(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    if sudo_ok {
        Ok(())
    } else {
        Err("read-only install path (no write/sudo permission)".into())
    }
}

fn relaunch(exe: &Path) {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let _ = Command::new(exe)
        .args(args)
        .env("HUD_UPDATED", "1")
        .exec();
}

#[allow(clippy::too_many_arguments)]
fn render_update_screen(
    frame: &mut Frame,
    cfg: &UpdateConfig<'_>,
    repo: &str,
    latest_tag: &str,
    stage: &UiStage,
    downloaded: u64,
    total: Option<u64>,
    speed_bps: f64,
    tick: usize,
) {
    let area = frame.area();
    let bg = cfg.bg;
    frame.render_widget(Block::default().style(Style::default().bg(bg)), area);
    let buf = frame.buffer_mut();

    let alpha = match stage {
        UiStage::Relaunching(started) => {
            let p = (started.elapsed().as_secs_f64() / RELAUNCH_FADE_SECS).clamp(0.0, 1.0);
            if p > 0.35 {
                1.0 - smoothstep((p - 0.35) / 0.65)
            } else {
                1.0
            }
        }
        _ => 1.0,
    };

    let card_w = area.width.saturating_sub(12).clamp(44, 68);
    let card_h = 11u16.min(area.height.saturating_sub(2));
    if card_w < 34 || card_h < 9 {
        return;
    }

    let card = Rect {
        x: area.x + (area.width.saturating_sub(card_w)) / 2,
        y: area.y + (area.height.saturating_sub(card_h)) / 2,
        width: card_w,
        height: card_h,
    };

    let chrome_c = lerp_color(bg, CHROME, alpha);
    let rule_c = lerp_color(bg, RULE, alpha);
    let fg_c = lerp_color(bg, FG, alpha);
    let silver_c = lerp_color(bg, SILVER, alpha);
    let dim_c = lerp_color(bg, DIM, alpha);
    let acc_c = lerp_color(bg, cfg.accent, alpha);
    let ok_c = lerp_color(bg, OK_GREEN, alpha);
    let err_c = lerp_color(bg, ERR_RED, alpha);

    draw_card_frame(buf, card, area, bg, chrome_c, rule_c);

    let ix = card.x + 3;
    let iw = card.width.saturating_sub(6) as usize;
    let pulse = (tick / 10) % 2 == 0;
    let name_upper = cfg.binary_name.to_ascii_uppercase();

    let (dot, dot_col, heading) = match stage {
        UiStage::Downloading | UiStage::Verifying | UiStage::Installing => (
            if pulse { "● " } else { "○ " },
            acc_c,
            format!("UPDATE DETECTED  //  {name_upper}"),
        ),
        UiStage::Relaunching(_) => (
            "● ",
            ok_c,
            format!("UPDATE INSTALLED  //  RELAUNCHING {name_upper}"),
        ),
        UiStage::Failed(_, _) => ("● ", err_c, format!("UPDATE SKIPPED  //  {name_upper}")),
    };

    write_str(buf, ix, card.y + 1, dot, dot_col, bg, true, card);
    write_str(
        buf,
        ix + 2,
        card.y + 1,
        &truncate_right(&heading, iw.saturating_sub(2)),
        fg_c,
        bg,
        true,
        card,
    );
    for i in 0..iw {
        set_cell(buf, ix + i as u16, card.y + 2, "─", rule_c, bg);
    }

    let ver_line = format!(
        "v{}  →  {}   ·   {}",
        cfg.current_version, latest_tag, repo
    );
    write_str(
        buf,
        ix,
        card.y + 3,
        &truncate_right(&ver_line, iw),
        silver_c,
        bg,
        false,
        card,
    );

    // Status line
    let status_line = match stage {
        UiStage::Downloading => {
            if let Some(tot) = total {
                let pct = (downloaded as f64 * 100.0 / tot.max(1) as f64).clamp(0.0, 100.0);
                format!(
                    "DOWNLOADING  {} / {}  ({:.0}%)  ·  {}/s",
                    fmt_bytes(downloaded),
                    fmt_bytes(tot),
                    pct,
                    fmt_bytes(speed_bps as u64)
                )
            } else {
                format!(
                    "DOWNLOADING  {}  ·  {}/s",
                    fmt_bytes(downloaded),
                    fmt_bytes(speed_bps as u64)
                )
            }
        }
        UiStage::Verifying => "VERIFYING ELF BINARY & SHA256 CHECKSUM...".into(),
        UiStage::Installing => "INSTALLING NEW BINARY ATOMICALLY...".into(),
        UiStage::Relaunching(_) => format!("READY · HANDING OFF TO {latest_tag}..."),
        UiStage::Failed(reason, _) => format!("{reason} · launching current version"),
    };
    let st_col = match stage {
        UiStage::Failed(_, _) => err_c,
        UiStage::Relaunching(_) => ok_c,
        _ => fg_c,
    };
    write_str(
        buf,
        ix,
        card.y + 5,
        &truncate_right(&status_line, iw),
        st_col,
        bg,
        false,
        card,
    );

    // Segmented progress / scanner bar
    let bar_y = card.y + 7;
    match stage {
        UiStage::Downloading => {
            if let Some(tot) = total {
                let frac = (downloaded as f64 / tot.max(1) as f64).clamp(0.0, 1.0);
                draw_progress_bar(buf, ix, bar_y, iw, frac, fg_c, acc_c, rule_c, bg);
            } else {
                draw_scanner_bar(buf, ix, bar_y, iw, tick, acc_c, rule_c, bg);
            }
        }
        UiStage::Verifying | UiStage::Installing => {
            draw_scanner_bar(buf, ix, bar_y, iw, tick, acc_c, rule_c, bg);
        }
        UiStage::Relaunching(_) => {
            draw_progress_bar(buf, ix, bar_y, iw, 1.0, fg_c, ok_c, rule_c, bg);
        }
        UiStage::Failed(_, _) => {
            for i in 0..iw {
                set_cell(buf, ix + i as u16, bar_y, "─", err_c, bg);
            }
        }
    }

    let foot = if cfg.interactive && matches!(stage, UiStage::Downloading) {
        "ESC SKIP UPDATE   ·   AUTO-RELAUNCH ON COMPLETE"
    } else {
        "AUTO-UPDATE   ·   SET HUD_NO_UPDATE=1 TO DISABLE"
    };
    write_str(
        buf,
        ix,
        card.y + 9,
        &truncate_right(foot, iw),
        dim_c,
        bg,
        false,
        card,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_progress_bar(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    w: usize,
    frac: f64,
    fg: Color,
    tip_col: Color,
    empty_col: Color,
    bg: Color,
) {
    let filled = ((w as f64) * frac.clamp(0.0, 1.0)).round() as usize;
    let tip = filled.min(5);
    let solid = filled.saturating_sub(tip);
    let empty = w.saturating_sub(filled);
    let mut cx = x;
    for _ in 0..solid {
        set_cell(buf, cx, y, "▌", fg, bg);
        cx += 1;
    }
    for _ in 0..tip {
        set_cell(buf, cx, y, "▌", tip_col, bg);
        cx += 1;
    }
    for _ in 0..empty {
        set_cell(buf, cx, y, "─", empty_col, bg);
        cx += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_scanner_bar(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    w: usize,
    tick: usize,
    acc: Color,
    empty_col: Color,
    bg: Color,
) {
    let seg = 10usize.min(w);
    let travel = w.saturating_sub(seg).max(1);
    let pos = (tick / 2) % (travel * 2);
    let left = if pos <= travel { pos } else { travel * 2 - pos };
    for i in 0..w {
        let (sym, col) = if i >= left && i < left + seg {
            ("▌", acc)
        } else {
            ("─", empty_col)
        };
        set_cell(buf, x + i as u16, y, sym, col, bg);
    }
}

fn draw_card_frame(
    buf: &mut Buffer,
    card: Rect,
    screen: Rect,
    bg: Color,
    chrome: Color,
    rule: Color,
) {
    let x0 = card.x;
    let y0 = card.y;
    let x1 = card.x + card.width.saturating_sub(1);
    let y1 = card.y + card.height.saturating_sub(1);
    let mid_y = y0 + card.height / 2;

    set_cell(buf, x0, y0, "┌", chrome, bg);
    set_cell(buf, x0 + 1, y0, "─", rule, bg);
    set_cell(buf, x1, y0, "┐", chrome, bg);
    set_cell(buf, x1 - 1, y0, "─", rule, bg);
    set_cell(buf, x0, y1, "└", chrome, bg);
    set_cell(buf, x0 + 1, y1, "─", rule, bg);
    set_cell(buf, x1, y1, "┘", chrome, bg);
    set_cell(buf, x1 - 1, y1, "─", rule, bg);

    set_cell(buf, x0, mid_y, "│", rule, bg);
    set_cell(buf, x1, mid_y, "│", rule, bg);
    if x0 >= screen.x + 2 {
        set_cell(buf, x0 - 2, mid_y, "+", chrome, bg);
    }
    if x1 + 2 < screen.x + screen.width {
        set_cell(buf, x1 + 2, mid_y, "+", chrome, bg);
    }
}

fn set_cell(buf: &mut Buffer, x: u16, y: u16, sym: &str, fg: Color, bg: Color) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_symbol(sym).set_style(Style::default().fg(fg).bg(bg));
    }
}

fn smoothstep(t: f64) -> f64 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn lerp_color(from: Color, to: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    match (from, to) {
        (Color::Rgb(r0, g0, b0), Color::Rgb(r1, g1, b1)) => Color::Rgb(
            (r0 as f64 + (r1 as f64 - r0 as f64) * t).round() as u8,
            (g0 as f64 + (g1 as f64 - g0 as f64) * t).round() as u8,
            (b0 as f64 + (b1 as f64 - b0 as f64) * t).round() as u8,
        ),
        _ => to,
    }
}

#[allow(clippy::too_many_arguments)]
fn write_str(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    s: &str,
    fg: Color,
    bg: Color,
    bold: bool,
    bounds: Rect,
) {
    let mut style = Style::default().fg(fg).bg(bg);
    if bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    for (i, ch) in s.chars().enumerate() {
        let px = x + i as u16;
        if px >= bounds.x + bounds.width || y >= bounds.y + bounds.height {
            break;
        }
        if let Some(cell) = buf.cell_mut((px, y)) {
            let mut b = [0u8; 4];
            cell.set_symbol(ch.encode_utf8(&mut b)).set_style(style);
        }
    }
}

fn truncate_right(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn fmt_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}
