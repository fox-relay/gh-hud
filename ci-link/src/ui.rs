use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::Block;
use ratatui::Frame;

use crate::tailscale::{MeshSnapshot, Peer};

const BG: Color = Color::Rgb(10, 11, 13);
const PANEL_HI: Color = Color::Rgb(20, 23, 28);
const FG: Color = Color::Rgb(228, 231, 237);
const SILVER: Color = Color::Rgb(166, 172, 182);
const DIM: Color = Color::Rgb(104, 110, 122);
const RULE: Color = Color::Rgb(48, 53, 64);
const CHROME: Color = Color::Rgb(82, 88, 100);
const ACCENT: Color = Color::Rgb(232, 122, 62);
const CYAN: Color = Color::Rgb(56, 244, 232);
const OK_GREEN: Color = Color::Rgb(142, 192, 156);
const ERR_RED: Color = Color::Rgb(235, 87, 87);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LaunchTarget {
    RomHud,
    SysHud,
    Shell,
}

impl LaunchTarget {
    pub const ALL: [Self; 3] = [Self::RomHud, Self::SysHud, Self::Shell];

    pub fn code(self) -> &'static str {
        match self {
            Self::RomHud => "01",
            Self::SysHud => "02",
            Self::Shell => "03",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::RomHud => "ROM BUILD HUD",
            Self::SysHud => "SYSTEM MONITOR",
            Self::Shell => "RUNNER SHELL",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::RomHud => "rom-hud · progress & stream",
            Self::SysHud => "sys-hud · auto glances fallback",
            Self::Shell => "interactive ssh · ci-debug",
        }
    }

    pub fn accent(self) -> Color {
        match self {
            Self::RomHud => ACCENT,
            Self::SysHud => CYAN,
            Self::Shell => SILVER,
        }
    }
}

pub fn render_menu(
    frame: &mut Frame,
    snap: &MeshSnapshot,
    peer_idx: usize,
    selected: usize,
    notice: Option<&str>,
    pulse: bool,
    assemble: Option<f64>,
) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(BG)), area);

    let buf = frame.buffer_mut();

    let chrome_alpha = assemble.map(|p| smoothstep(p / 0.40)).unwrap_or(1.0);
    if chrome_alpha > 0.01 {
        draw_outer_chrome(buf, area, chrome_alpha);
    }

    let card_w = (area.width.saturating_sub(12)).clamp(44, 70);
    let card_h = 17u16.min(area.height.saturating_sub(4));
    if card_w < 36 || card_h < 13 {
        let txt = snap
            .peers
            .get(peer_idx)
            .map(|p| format!("CI // {} ({})  [1]HUD [2]SYS [3]SH", p.name, p.ip))
            .unwrap_or_else(|| "CI // WAITING FOR RUNNER...".into());
        write_str(buf, area.x + 1, area.y + 1, &txt, FG, BG, false, area);
        return;
    }

    let card = Rect {
        x: area.x + (area.width.saturating_sub(card_w)) / 2,
        y: area.y + (area.height.saturating_sub(card_h)) / 2,
        width: card_w,
        height: card_h,
    };

    if assemble.map(|p| p < 0.22).unwrap_or(false) {
        return;
    }

    draw_card_frame(buf, card, area);

    let ix = card.x + 3;
    let iw = card.width.saturating_sub(6) as usize;

    let title = "CI // RUNNER COMMAND LINK";
    let tag = "TAILSCALE MESH";
    write_str(buf, ix, card.y + 1, title, FG, BG, true, card);
    if iw > title.len() + tag.len() + 2 {
        let tx = ix + (iw - tag.len()) as u16;
        write_str(buf, tx, card.y + 1, tag, DIM, BG, false, card);
    }
    draw_rule(buf, ix, card.y + 2, iw, RULE);

    let active_peer: Option<&Peer> = snap.peers.get(peer_idx);
    if let Some(p) = active_peer {
        let dot = if pulse { "● " } else { "○ " };
        let dot_col = if pulse { OK_GREEN } else { DIM };
        write_str(buf, ix, card.y + 3, dot, dot_col, BG, true, card);
        write_str(
            buf,
            ix + 2,
            card.y + 3,
            &truncate_right(&p.name, iw.saturating_sub(18)),
            FG,
            BG,
            true,
            card,
        );
        let ip_x = ix + iw.saturating_sub(p.ip.len()) as u16;
        write_str(buf, ip_x, card.y + 3, &p.ip, CYAN, BG, false, card);

        let mut meta_parts = Vec::new();
        if let Some(st) = &p.stage {
            meta_parts.push(st.clone());
        }
        if let Some(rid) = &p.run_id {
            meta_parts.push(format!("RUN #{rid}"));
        }
        meta_parts.push(p.link.clone());
        if snap.peers.len() > 1 {
            meta_parts.push(format!("NODE {}/{} [←/→]", peer_idx + 1, snap.peers.len()));
        }
        let meta = truncate_right(&meta_parts.join("  ·  "), iw.saturating_sub(2));
        write_str(buf, ix + 2, card.y + 4, &meta, DIM, BG, false, card);
    } else if let Some(err) = &snap.error {
        write_str(buf, ix, card.y + 3, "● ", ERR_RED, BG, true, card);
        write_str(
            buf,
            ix + 2,
            card.y + 3,
            &truncate_right(err, iw.saturating_sub(2)),
            ERR_RED,
            BG,
            false,
            card,
        );
        write_str(
            buf,
            ix + 2,
            card.y + 4,
            "Ensure tailscaled is running on this machine.",
            DIM,
            BG,
            false,
            card,
        );
    } else {
        let dot = if pulse { "● " } else { "○ " };
        write_str(buf, ix, card.y + 3, dot, ACCENT, BG, true, card);
        write_str(
            buf,
            ix + 2,
            card.y + 3,
            "NO ACTIVE CI RUNNER ONLINE",
            SILVER,
            BG,
            true,
            card,
        );
        write_str(
            buf,
            ix + 2,
            card.y + 4,
            "Watching Tailscale mesh · select an option to auto-wait",
            DIM,
            BG,
            false,
            card,
        );
    }

    draw_rule(buf, ix, card.y + 5, iw, RULE);

    for (idx, opt) in LaunchTarget::ALL.iter().enumerate() {
        let row_y = card.y + 7 + (idx as u16) * 2;
        if row_y + 2 >= card.y + card.height {
            break;
        }
        let is_sel = idx == selected;
        let row_bg = if is_sel { PANEL_HI } else { BG };
        let accent = opt.accent();

        for x in ix..ix + iw as u16 {
            if let Some(cell) = buf.cell_mut((x, row_y)) {
                cell.set_symbol(" ").set_style(Style::default().bg(row_bg));
            }
        }

        let marker = if is_sel { "▸ " } else { "  " };
        let marker_col = if is_sel { accent } else { DIM };
        let code_str = format!("[{}] ", opt.code());
        let title_col = if is_sel { FG } else { SILVER };
        let sub_col = if is_sel { SILVER } else { DIM };

        write_str(buf, ix, row_y, marker, marker_col, row_bg, is_sel, card);
        write_str(buf, ix + 2, row_y, &code_str, marker_col, row_bg, is_sel, card);
        write_str(buf, ix + 7, row_y, opt.title(), title_col, row_bg, is_sel, card);

        let sub = opt.subtitle();
        let left_used = 7 + opt.title().len() + 2;
        if iw > left_used + 8 {
            let sub_max = iw - left_used;
            let sub_t = truncate_right(sub, sub_max);
            let sub_x = ix + (iw - sub_t.chars().count()) as u16;
            write_str(buf, sub_x, row_y, &sub_t, sub_col, row_bg, false, card);
        }
    }

    let foot_rule_y = card.y + card.height.saturating_sub(3);
    let foot_y = card.y + card.height.saturating_sub(2);
    draw_rule(buf, ix, foot_rule_y, iw, RULE);

    if let Some(msg) = notice {
        write_str(buf, ix, foot_y, &truncate_right(msg, iw), ACCENT, BG, false, card);
    } else {
        let hints = "↑↓ MOVE   ENTER CONNECT   1-3 QUICK   R RESCAN   Q QUIT";
        let hx = ix + iw.saturating_sub(hints.chars().count()) as u16 / 2;
        write_str(
            buf,
            hx.max(ix),
            foot_y,
            &truncate_right(hints, iw),
            DIM,
            BG,
            false,
            card,
        );
    }

    if let Some(p) = assemble {
        let card_t = ((p - 0.22) / 0.78).clamp(0.0, 1.0);
        let wipe_rect = Rect {
            x: card.x.saturating_sub(2).max(area.x + 2),
            y: card.y,
            width: (card.width + 4).min(area.width.saturating_sub(4)),
            height: card.height,
        };
        wipe_block(buf, wipe_rect, card_t);
    }
}

/// Live animated handshake screen rendered while the background SSH ControlMaster authenticates,
/// followed by a smooth fade-out once the tunnel is locked and ready for instant TTY handoff.
pub fn render_connecting(
    frame: &mut Frame,
    target: LaunchTarget,
    peer: &Peer,
    elapsed_secs: f64,
    tick: usize,
    handoff_fade: Option<f64>, // None while handshaking; Some(0.0..1.0) once locked
) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(BG)), area);
    let buf = frame.buffer_mut();

    let locked = handoff_fade.is_some();
    let alpha = match handoff_fade {
        Some(f) if f > 0.35 => 1.0 - smoothstep((f - 0.35) / 0.65),
        _ => 1.0,
    };

    draw_outer_chrome(buf, area, alpha);

    let card_w = (area.width.saturating_sub(14)).clamp(46, 68);
    let card_h = 13u16.min(area.height.saturating_sub(4));
    let card = Rect {
        x: area.x + (area.width.saturating_sub(card_w)) / 2,
        y: area.y + (area.height.saturating_sub(card_h)) / 2,
        width: card_w,
        height: card_h,
    };

    let chrome_c = lerp_color(BG, CHROME, alpha);
    let rule_c = lerp_color(BG, RULE, alpha);
    let fg_c = lerp_color(BG, FG, alpha);
    let silver_c = lerp_color(BG, SILVER, alpha);
    let dim_c = lerp_color(BG, DIM, alpha);
    let ok_c = lerp_color(BG, OK_GREEN, alpha);
    let acc_c = lerp_color(BG, target.accent(), alpha);

    draw_card_frame_colored(buf, card, area, chrome_c, rule_c);

    let ix = card.x + 3;
    let iw = card.width.saturating_sub(6) as usize;
    let pulse = (tick / 10) % 2 == 0;

    // Header
    let dot = if locked || pulse { "● " } else { "○ " };
    let dot_col = if locked { ok_c } else { acc_c };
    let head = if locked {
        format!("LINK LOCKED  //  {}", target.title())
    } else {
        format!("ESTABLISHING LINK  //  {}", target.title())
    };
    write_str(buf, ix, card.y + 1, dot, dot_col, BG, true, card);
    write_str(
        buf,
        ix + 2,
        card.y + 1,
        &truncate_right(&head, iw.saturating_sub(2)),
        fg_c,
        BG,
        true,
        card,
    );
    draw_rule(buf, ix, card.y + 2, iw, rule_c);

    // Target node info
    let route = format!(
        "ci-debug@{}  ·  {}  ·  {}",
        peer.ip,
        peer.name,
        peer.stage.as_deref().unwrap_or(&peer.link)
    );
    write_str(buf, ix, card.y + 3, &truncate_right(&route, iw), silver_c, BG, false, card);

    // 3 live handshake stage lines
    let spinner = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let sp = spinner[(tick / 2) % spinner.len()];

    write_str(buf, ix, card.y + 5, "[OK]", ok_c, BG, true, card);
    write_str(
        buf,
        ix + 5,
        card.y + 5,
        &truncate_right(&format!("Tailscale route resolved ({})", peer.link), iw.saturating_sub(5)),
        dim_c,
        BG,
        false,
        card,
    );

    if locked {
        write_str(buf, ix, card.y + 6, "[OK]", ok_c, BG, true, card);
        write_str(buf, ix + 5, card.y + 6, "SSH tunnel & key authentication verified", dim_c, BG, false, card);
        write_str(buf, ix, card.y + 7, "[>>]", acc_c, BG, true, card);
        write_str(buf, ix + 5, card.y + 7, "Engaging remote TTY handoff...", fg_c, BG, true, card);
    } else {
        let auth_tag = format!("[{sp} ]");
        write_str(buf, ix, card.y + 6, &auth_tag, acc_c, BG, true, card);
        write_str(
            buf,
            ix + 5,
            card.y + 6,
            "Negotiating encrypted SSH tunnel & key auth...",
            fg_c,
            BG,
            false,
            card,
        );
        write_str(buf, ix, card.y + 7, "[  ]", dim_c, BG, false, card);
        write_str(buf, ix + 5, card.y + 7, "Remote TTY handoff pending", dim_c, BG, false, card);
    }

    // Animated progress / scanner bar
    let bar_y = card.y + 9;
    if locked {
        for i in 0..iw {
            let col = if i + 5 >= iw { acc_c } else { fg_c };
            set_cell(buf, ix + i as u16, bar_y, "▌", col);
        }
    } else {
        let seg = 10usize.min(iw);
        let travel = iw.saturating_sub(seg).max(1);
        let pos = (tick / 2) % (travel * 2);
        let left = if pos <= travel { pos } else { travel * 2 - pos };
        for i in 0..iw {
            let (sym, col) = if i >= left && i < left + seg {
                if i == left + seg - 1 || i == left {
                    ("▌", fg_c)
                } else {
                    ("▌", acc_c)
                }
            } else {
                ("─", rule_c)
            };
            set_cell(buf, ix + i as u16, bar_y, sym, col);
        }
    }

    let foot = if locked {
        format!("HANDOFF READY  ·  {:.1}s", elapsed_secs)
    } else {
        format!("ELAPSED {:.1}s   ·   ESC CANCEL   ·   Q QUIT", elapsed_secs)
    };
    write_str(buf, ix, card.y + 11, &truncate_right(&foot, iw), dim_c, BG, false, card);
}

/// Auto-wait / stage-handoff reconnect screen when no runner is online or sshd is still booting.
pub fn render_waiting(
    frame: &mut Frame,
    target: LaunchTarget,
    elapsed_secs: f64,
    tick: usize,
    reason: &str,
) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(BG)), area);
    let buf = frame.buffer_mut();

    draw_outer_chrome(buf, area, 1.0);

    let card_w = (area.width.saturating_sub(14)).clamp(44, 68);
    let card_h = 10u16.min(area.height.saturating_sub(4));
    let card = Rect {
        x: area.x + (area.width.saturating_sub(card_w)) / 2,
        y: area.y + (area.height.saturating_sub(card_h)) / 2,
        width: card_w,
        height: card_h,
    };

    draw_card_frame(buf, card, area);

    let ix = card.x + 3;
    let iw = card.width.saturating_sub(6) as usize;
    let pulse = (tick / 12) % 2 == 0;

    let head = format!(
        "{} STANDBY  //  {}",
        if pulse { "●" } else { "○" },
        target.title()
    );
    write_str(buf, ix, card.y + 2, &truncate_right(&head, iw), FG, BG, true, card);
    write_str(buf, ix, card.y + 3, &truncate_right(reason, iw), DIM, BG, false, card);

    let seg = 8usize.min(iw);
    let travel = iw.saturating_sub(seg).max(1);
    let pos = (tick / 2) % (travel * 2);
    let left = if pos <= travel { pos } else { travel * 2 - pos };
    let bar_y = card.y + 5;
    for i in 0..iw {
        let (sym, col) = if i >= left && i < left + seg {
            ("▌", target.accent())
        } else {
            ("─", RULE)
        };
        set_cell(buf, ix + i as u16, bar_y, sym, col);
    }

    let mins = (elapsed_secs as u64) / 60;
    let secs = (elapsed_secs as u64) % 60;
    let foot = format!("ELAPSED {mins:02}:{secs:02}   ·   ESC MENU   ·   Q QUIT");
    write_str(buf, ix, card.y + 7, &truncate_right(&foot, iw), DIM, BG, false, card);
}

fn draw_card_frame(buf: &mut Buffer, card: Rect, screen: Rect) {
    draw_card_frame_colored(buf, card, screen, CHROME, RULE);
}

fn draw_card_frame_colored(
    buf: &mut Buffer,
    card: Rect,
    screen: Rect,
    chrome: Color,
    rule: Color,
) {
    let x0 = card.x;
    let y0 = card.y;
    let x1 = card.x + card.width.saturating_sub(1);
    let y1 = card.y + card.height.saturating_sub(1);
    let mid_y = y0 + card.height / 2;

    set_cell(buf, x0, y0, "┌", chrome);
    set_cell(buf, x0 + 1, y0, "─", rule);
    set_cell(buf, x1, y0, "┐", chrome);
    set_cell(buf, x1 - 1, y0, "─", rule);
    set_cell(buf, x0, y1, "└", chrome);
    set_cell(buf, x0 + 1, y1, "─", rule);
    set_cell(buf, x1, y1, "┘", chrome);
    set_cell(buf, x1 - 1, y1, "─", rule);

    set_cell(buf, x0, mid_y, "│", rule);
    set_cell(buf, x1, mid_y, "│", rule);
    if x0 >= screen.x + 2 {
        set_cell(buf, x0 - 2, mid_y, "+", chrome);
    }
    if x1 + 2 < screen.x + screen.width {
        set_cell(buf, x1 + 2, mid_y, "+", chrome);
    }
}

fn draw_outer_chrome(buf: &mut Buffer, area: Rect, alpha: f64) {
    if area.width < 14 || area.height < 8 {
        return;
    }
    let chrome = lerp_color(BG, CHROME, alpha);
    let rule = lerp_color(BG, RULE, alpha);

    let x0 = area.x + 1;
    let y0 = area.y + 1;
    let x1 = area.x + area.width.saturating_sub(2);
    let y1 = area.y + area.height.saturating_sub(2);

    for &(cx, cy, dx, dy) in &[
        (x0, y0, 1i32, 1i32),
        (x1, y0, -1, 1),
        (x0, y1, 1, -1),
        (x1, y1, -1, -1),
    ] {
        set_cell(buf, cx, cy, "+", chrome);
        let hx = (cx as i32 + dx * 2).clamp(0, u16::MAX as i32) as u16;
        let vy = (cy as i32 + dy * 2).clamp(0, u16::MAX as i32) as u16;
        set_cell(buf, hx, cy, "─", rule);
        set_cell(buf, cx, vy, "│", rule);
    }

    let ruler_w = (area.width / 5).clamp(13, 27);
    let rx0 = area.x + (area.width.saturating_sub(ruler_w)) / 2;
    let rmid = rx0 + ruler_w / 2;
    for i in 0..ruler_w {
        let x = rx0 + i;
        let sym = if x == rmid {
            "│"
        } else if i % 4 == 0 {
            "╷"
        } else {
            "╵"
        };
        let col = if x == rmid { chrome } else { rule };
        set_cell(buf, x, y0, sym, col);
        set_cell(buf, x, y1, sym, col);
    }

    let mid_y = area.y + area.height / 2;
    let half_h = (area.height / 6).clamp(3, 6);
    for dy in -(half_h as i32)..=(half_h as i32) {
        let y = (mid_y as i32 + dy).clamp(y0 as i32 + 2, y1 as i32 - 2) as u16;
        let sym = if dy == 0 {
            "┼"
        } else if dy % 2 == 0 {
            "─"
        } else {
            "·"
        };
        let col = if dy == 0 { chrome } else { rule };
        set_cell(buf, x0, y, sym, col);
        set_cell(buf, x1, y, sym, col);
    }
}

fn draw_rule(buf: &mut Buffer, x: u16, y: u16, width: usize, color: Color) {
    for i in 0..width {
        set_cell(buf, x + i as u16, y, "─", color);
    }
}

fn set_cell(buf: &mut Buffer, x: u16, y: u16, sym: &str, fg: Color) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_symbol(sym).set_style(Style::default().fg(fg).bg(BG));
    }
}

fn wipe_block(buf: &mut Buffer, rect: Rect, t: f64) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let eased = smoothstep(t);
    let frontier = (eased * rect.height as f64).floor() as u16;
    for dy in 0..rect.height {
        let y = rect.y + dy;
        if dy > frontier {
            for px in rect.x..rect.x + rect.width {
                if let Some(cell) = buf.cell_mut((px, y)) {
                    cell.set_symbol(" ").set_style(Style::default().bg(BG));
                }
            }
        } else if dy == frontier && t < 0.96 {
            for px in rect.x..rect.x + rect.width {
                if let Some(cell) = buf.cell_mut((px, y)) {
                    if cell.symbol() != " " {
                        cell.set_fg(ACCENT);
                    }
                }
            }
        }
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
