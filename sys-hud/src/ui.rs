use std::f64::consts::TAU;

use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use crate::telemetry::{fmt_bytes_compact, fmt_rate_compact, fmt_uptime, SortMode, SysState};

const BG: Color = Color::Rgb(4, 10, 13);
const CYAN: Color = Color::Rgb(56, 244, 232);
const CYAN_SOFT: Color = Color::Rgb(34, 198, 198);
const TEAL: Color = Color::Rgb(26, 148, 158);
const DIM_TEAL: Color = Color::Rgb(19, 82, 92);
const DARK_FILL: Color = Color::Rgb(11, 52, 62);
const DARK_TRACK: Color = Color::Rgb(18, 52, 62);
const DARK_LINE: Color = Color::Rgb(13, 44, 52);
const WHITE: Color = Color::Rgb(234, 252, 255);
const SILVER: Color = Color::Rgb(142, 190, 196);
const GOLD: Color = Color::Rgb(242, 188, 76);
const ERR_RED: Color = Color::Rgb(238, 92, 92);

// Exact palettes from ascii-magic/binary-stars
const STAR_A_GRAD: [Color; 10] = [
    Color::Rgb(58, 18, 6),
    Color::Rgb(101, 34, 9),
    Color::Rgb(145, 55, 11),
    Color::Rgb(192, 82, 14),
    Color::Rgb(224, 119, 26),
    Color::Rgb(245, 156, 48),
    Color::Rgb(255, 192, 80),
    Color::Rgb(255, 224, 144),
    Color::Rgb(255, 245, 202),
    Color::Rgb(255, 255, 255),
];

const STAR_B_GRAD: [Color; 10] = [
    Color::Rgb(8, 26, 58),
    Color::Rgb(15, 47, 101),
    Color::Rgb(26, 74, 145),
    Color::Rgb(42, 106, 192),
    Color::Rgb(74, 147, 224),
    Color::Rgb(116, 185, 245),
    Color::Rgb(168, 220, 255),
    Color::Rgb(216, 240, 255),
    Color::Rgb(245, 252, 255),
    Color::Rgb(255, 255, 255),
];

const TRAIL_A: [Color; 4] = [
    Color::Rgb(74, 30, 10),
    Color::Rgb(122, 58, 18),
    Color::Rgb(176, 96, 30),
    Color::Rgb(224, 138, 48),
];

const TRAIL_B: [Color; 4] = [
    Color::Rgb(16, 42, 74),
    Color::Rgb(26, 74, 122),
    Color::Rgb(42, 112, 176),
    Color::Rgb(90, 160, 224),
];

const STAR_DIM: Color = Color::Rgb(90, 96, 128);
const STAR_BRIGHT: Color = Color::Rgb(200, 208, 240);
const CM_COLOR: Color = Color::Rgb(90, 100, 120);

const KEPLER_P: f64 = 9.0;
const KEPLER_E: f64 = 0.55;
const KEPLER_M1: f64 = 0.68;
const KEPLER_M2: f64 = 0.32;
const KEPLER_NTR: usize = 140;
const ORBIT_SPEED: f64 = 0.5; // Smooth 0.5x playback speed

pub fn render(frame: &mut Frame, sys: &SysState, anim_t: f64, assemble: Option<f64>) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(BG)), area);

    if area.width < 60 || area.height < 18 {
        let msg = Paragraph::new(format!(
            "{}  CPU {:.1}%  MEM {:.1}%  LOAD {:.2}",
            sys.host.hostname,
            sys.cpu_pct,
            sys.mem_pct(),
            sys.load_1m
        ))
        .style(Style::default().fg(CYAN).bg(BG));
        frame.render_widget(msg, area);
        return;
    }

    let pad_x = if area.width >= 110 { 2 } else { 1 };
    let inner = Rect {
        x: area.x + pad_x,
        y: area.y,
        width: area.width.saturating_sub(pad_x * 2),
        height: area.height,
    };

    let compact = inner.height < 30;
    let core_h = if compact {
        16
    } else {
        ((inner.height as f64) * 0.50).round().clamp(18.0, 22.0) as u16
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),      // Block 0: Header
            Constraint::Length(core_h), // Blocks 1-3: Left | Center Binary Stars | Right
            Constraint::Length(1),      // Breathing gap
            Constraint::Min(7),         // Block 4: Full-height process table
        ])
        .split(inner);

    // Block 0 (0.0..1.0): Top Host Header
    if assemble.map(|p| p >= 0.0).unwrap_or(true) {
        draw_header(frame, rows[0], sys);
        if let Some(p) = assemble.filter(|&p| p < 1.0) {
            wipe_block(frame.buffer_mut(), rows[0], p);
        }
    }

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(26),
            Constraint::Percentage(44),
            Constraint::Percentage(30),
        ])
        .split(rows[1]);

    // Block 1 (1.0..2.0): Crisp CPU Ring Gauge + Horizontal Bars
    if assemble.map(|p| p >= 1.0).unwrap_or(true) {
        draw_left_column(frame, cols[0], sys, compact);
        if let Some(p) = assemble.filter(|&p| p < 2.0) {
            wipe_block(frame.buffer_mut(), cols[0], p - 1.0);
        }
    }

    // Block 2 (2.0..3.0): Floating Kepler Binary Stars
    if assemble.map(|p| p >= 2.0).unwrap_or(true) {
        draw_binary_stars(frame, cols[1], sys, anim_t);
        if let Some(p) = assemble.filter(|&p| p < 3.0) {
            wipe_block(frame.buffer_mut(), cols[1], p - 2.0);
        }
    }

    // Block 3 (3.0..4.0): Gradient CPU Spectrum + Auto-Ranged MEM/SWAP Telemetry
    if assemble.map(|p| p >= 3.0).unwrap_or(true) {
        draw_right_column(frame, cols[2], sys);
        if let Some(p) = assemble.filter(|&p| p < 4.0) {
            wipe_block(frame.buffer_mut(), cols[2], p - 3.0);
        }
    }

    // Block 4 (4.0..5.0): Glances Process Table
    if assemble.map(|p| p >= 4.0).unwrap_or(true) {
        draw_process_table(frame, rows[3], sys);
        if let Some(p) = assemble.filter(|&p| p < 5.0) {
            wipe_block(frame.buffer_mut(), rows[3], p - 4.0);
        }
    }
}

fn draw_header(frame: &mut Frame, area: Rect, sys: &SysState) {
    let left = format!(
        "{}  //  {}  ·  Linux {}  ·  IP {}",
        sys.host.hostname, sys.host.os_name, sys.host.kernel, sys.host.ip_addr
    );
    let right = format!("UP {}  ·  {}", fmt_uptime(sys.uptime_secs), sys.utc_clock);
    let max_left = (area.width as usize).saturating_sub(right.chars().count() + 2);
    let left_t = truncate_right(&left, max_left);
    let gap = (area.width as usize).saturating_sub(left_t.chars().count() + right.chars().count());

    let row0 = Line::from(vec![
        Span::styled(left_t, Style::default().fg(CYAN).add_modifier(Modifier::BOLD)),
        Span::raw(" ".repeat(gap)),
        Span::styled(right, Style::default().fg(SILVER)),
    ]);

    let cpu_info = format!(
        "{} ({}c)   │   IO R {}  W {}   │   NET ↓{}  ↑{}",
        sys.host.cpu_model,
        sys.host.cores,
        fmt_rate_compact(sys.disk.read_bps),
        fmt_rate_compact(sys.disk.write_bps),
        fmt_rate_compact(sys.net.rx_bps),
        fmt_rate_compact(sys.net.tx_bps),
    );
    let row1 = Line::from(Span::styled(
        truncate_right(&cpu_info, area.width as usize),
        Style::default().fg(DIM_TEAL),
    ));

    frame.render_widget(
        Paragraph::new(vec![row0, row1]).style(Style::default().bg(BG)),
        area,
    );
}

fn draw_left_column(frame: &mut Frame, area: Rect, sys: &SysState, compact: bool) {
    let gauge_h = if compact {
        8
    } else {
        area.height.saturating_sub(8).clamp(10, 12)
    };
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(gauge_h),
            Constraint::Length(1),
            Constraint::Min(7),
        ])
        .split(area);

    draw_ring_gauge(frame, parts[0], sys);
    draw_horizontal_bars(frame, parts[2], sys);
}

/// Crisp, unblurred half-block circular CPU ring gauge.
fn draw_ring_gauge(frame: &mut Frame, area: Rect, sys: &SysState) {
    if area.width < 14 || area.height < 6 {
        return;
    }

    let buf = frame.buffer_mut();
    let label = format!("CPU · LOAD {:.2}", sys.load_1m);
    draw_brackets_labeled(buf, area, TEAL, &label);

    let inner = Rect {
        x: area.x + 2,
        y: area.y + 1,
        width: area.width.saturating_sub(4),
        height: area.height.saturating_sub(2),
    };
    if inner.width < 6 || inner.height < 4 {
        return;
    }

    let pix_w = inner.width as f64;
    let pix_h = (inner.height as f64) * 2.0;
    let cx = pix_w / 2.0;
    let cy = pix_h / 2.0;
    let r_out = (pix_w.min(pix_h) * 0.48).max(4.5);
    let thickness = (r_out * 0.17).clamp(1.15, 1.55);
    let r_in = (r_out - thickness).max(2.5);

    let pct = sys.cpu_pct.clamp(0.0, 100.0);
    let fill_frac = pct / 100.0;
    let arc_col = level_color(pct);

    // Pure sharp coverage — zero muddy alpha blur
    let sample_pixel = |px: f64, py: f64| -> Color {
        let dx = px - cx;
        let dy = py - cy;
        let r = (dx * dx + dy * dy).sqrt();
        if r < r_in || r > r_out {
            return BG;
        }
        let mut ang = dx.atan2(-dy);
        if ang < 0.0 {
            ang += TAU;
        }
        let frac = ang / TAU;
        if fill_frac > 0.005 && frac <= fill_frac {
            if (fill_frac - frac) < 0.035 {
                WHITE
            } else {
                arc_col
            }
        } else {
            // Subtle 12-tick dial notches along the inactive track
            let tick = ((frac * 24.0) % 1.0) < 0.14;
            if tick {
                DIM_TEAL
            } else {
                DARK_TRACK
            }
        }
    };

    for row in 0..inner.height {
        let py_top = (row as f64) * 2.0 + 0.5;
        let py_bot = py_top + 1.0;
        for col in 0..inner.width {
            let px = (col as f64) + 0.5;
            let top_c = sample_pixel(px, py_top);
            let bot_c = sample_pixel(px, py_bot);
            paint_half_block(buf, inner.x + col, inner.y + row, top_c, bot_c);
        }
    }

    let pct_label = format!("{:.0}%", pct);
    let tx = inner.x + inner.width.saturating_sub(pct_label.len() as u16) / 2;
    let ty = inner.y + inner.height / 2;
    write_str(buf, tx, ty, &pct_label, WHITE, true, inner);
}

fn draw_horizontal_bars(frame: &mut Frame, area: Rect, sys: &SysState) {
    let cg_row = if let (Some(u), Some(h)) = (sys.mem.cg_used, sys.mem.cg_high) {
        let p = (u as f64 * 100.0 / h.max(1) as f64).clamp(0.0, 100.0);
        ("CGR", p, format!("{:.0}%", p), level_color(p))
    } else {
        let total_bps = sys.net.rx_bps + sys.net.tx_bps;
        let p = if total_bps <= 1.0 {
            0.0
        } else {
            ((total_bps.log10() - 2.5) * 19.0).clamp(2.0, 100.0)
        };
        ("NET", p, fmt_rate_compact(total_bps), TEAL)
    };

    let psi = sys.mem.psi_full.unwrap_or(0.0);
    let psi_col = if psi >= 60.0 {
        ERR_RED
    } else if psi >= 20.0 {
        GOLD
    } else {
        CYAN
    };

    let items: [(&str, f64, String, Color); 7] = [
        (
            "CPU",
            sys.cpu_pct,
            format!("{:.0}%", sys.cpu_pct),
            level_color(sys.cpu_pct),
        ),
        (
            "MEM",
            sys.mem_pct(),
            fmt_bytes_compact(sys.mem.ram_used),
            level_color(sys.mem_pct()),
        ),
        (
            "SWP",
            sys.swap_pct(),
            fmt_bytes_compact(sys.mem.swap_used),
            if sys.swap_pct() >= 75.0 { GOLD } else { CYAN },
        ),
        (
            "DSK",
            sys.disk_pct(),
            format!("{:.0}%", sys.disk_pct()),
            level_color(sys.disk_pct()),
        ),
        (
            "LOD",
            sys.load_pct().min(100.0),
            format!("{:.0}%", sys.load_pct()),
            if sys.load_pct() >= 100.0 { GOLD } else { CYAN },
        ),
        cg_row,
        ("PSI", psi.clamp(0.0, 100.0), format!("{:.0}%", psi), psi_col),
    ];

    let max_rows = area.height as usize;
    let bar_w = (area.width as usize).saturating_sub(12).max(4);
    let mut lines = Vec::with_capacity(max_rows);

    for (label, pct, val, col) in items.iter().take(max_rows) {
        let filled = ((pct.clamp(0.0, 100.0) / 100.0) * bar_w as f64).round() as usize;
        let empty = bar_w.saturating_sub(filled);
        lines.push(Line::from(vec![
            Span::styled(format!("{label:<4}"), Style::default().fg(DIM_TEAL)),
            Span::styled("▰".repeat(filled), Style::default().fg(*col)),
            Span::styled("▱".repeat(empty), Style::default().fg(DARK_LINE)),
            Span::raw("  "),
            Span::styled(format!("{val:>6}"), Style::default().fg(SILVER)),
        ]));
    }

    frame.render_widget(Paragraph::new(lines).style(Style::default().bg(BG)), area);
}

/// Kepler ellipse solver (8 Newton-Raphson iterations).
fn kepler_rel(t: f64) -> (f64, f64) {
    let m = (t / KEPLER_P).rem_euclid(1.0) * TAU;
    let mut e = m;
    for _ in 0..8 {
        e -= (e - KEPLER_E * e.sin() - m) / (1.0 - KEPLER_E * e.cos());
    }
    let x = e.cos() - KEPLER_E;
    let y = (1.0 - KEPLER_E * KEPLER_E).sqrt() * e.sin();
    (x, y)
}

/// Faithful port of `ascii-magic/binary-stars` scaled cleanly to the floating center area.
fn draw_binary_stars(frame: &mut Frame, area: Rect, sys: &SysState, anim_t: f64) {
    if area.width < 20 || area.height < 8 {
        return;
    }

    let sky = Rect {
        height: area.height.saturating_sub(1),
        ..area
    };
    let footer = Rect {
        y: area.y + area.height.saturating_sub(1),
        height: 1,
        ..area
    };

    let buf = frame.buffer_mut();
    let w = sky.width as f64;
    let h = sky.height as f64;
    let cx = w / 2.0;
    let cy = h / 2.0;

    // Scale relative to original 96x34 reference while preserving true aspect ratio
    let scale = (w / 96.0).min(h / 34.0).max(0.32);
    let sx = 40.0 * scale;
    let sy = 40.0 * 0.5 * 0.62 * scale;
    let (sr, cr) = 0.35_f64.sin_cos();

    let scr = |x: f64, y: f64| -> (f64, f64, f64) {
        (
            cx + (x * cr - y * sr) * sx,
            cy + (x * sr + y * cr) * sy,
            x * sr + y * cr,
        )
    };

    let pos = |t: f64| -> ((f64, f64, f64), (f64, f64, f64)) {
        let (x, y) = kepler_rel(t);
        (
            scr(-KEPLER_M2 * x, -KEPLER_M2 * y),
            scr(KEPLER_M1 * x, KEPLER_M1 * y),
        )
    };

    let t = anim_t * ORBIT_SPEED;
    let (a, b) = pos(t);
    let inv_scale = 1.0 / scale;

    // 1. Floating background starfield (no boxy sky fill) + inverse-square glow halos
    for row in 0..sky.height {
        let gy = sky.y + row;
        let fy = row as f64 + 0.5;
        for col in 0..sky.width {
            let gx = sky.x + col;
            let fx = col as f64 + 0.5;

            // Deterministic sparse deep-space stars
            let hash = ((col as u32).wrapping_mul(374_761_393)
                ^ (row as u32).wrapping_mul(668_265_263))
                % 1000;
            if hash >= 976 {
                let (sym, col_fg) = if hash >= 992 {
                    ("•", STAR_BRIGHT)
                } else if hash >= 988 {
                    ("·", STAR_BRIGHT)
                } else {
                    ("·", STAR_DIM)
                };
                if let Some(cell) = buf.cell_mut((gx, gy)) {
                    cell.set_symbol(sym).set_style(Style::default().fg(col_fg).bg(BG));
                }
            }

            // Glow halos scaled into original 96x34 metric space
            let da_x = (fx - a.0) * inv_scale;
            let da_y = (fy - a.1) * 2.0 * inv_scale;
            let db_x = (fx - b.0) * inv_scale;
            let db_y = (fy - b.1) * 2.0 * inv_scale;
            let ia = 16.0 / (da_x * da_x + da_y * da_y + 4.0);
            let ib = 7.0 / (db_x * db_x + db_y * db_y + 3.0);
            let intensity = ia + ib;
            if intensity < 0.06 {
                continue;
            }
            let lv = (intensity.sqrt() * 0.6).clamp(0.0, 1.0);
            let sym = if lv > 0.55 {
                "▓"
            } else if lv > 0.35 {
                "▒"
            } else if lv > 0.22 {
                "░"
            } else {
                "·"
            };
            let idx = ((lv * 9.0).floor() as usize).min(6);
            let col_fg = if ia * 1.1 > ib {
                STAR_A_GRAD[idx]
            } else {
                STAR_B_GRAD[idx]
            };
            if let Some(cell) = buf.cell_mut((gx, gy)) {
                cell.set_symbol(sym).set_style(Style::default().fg(col_fg).bg(BG));
            }
        }
    }

    // 2. Orbital trails sampled from the recent past (exact Kepler path)
    for k in (1..=KEPLER_NTR).rev() {
        let frac = k as f64 / KEPLER_NTR as f64;
        let (ta_pos, tb_pos) = pos(t - frac * KEPLER_P * 0.85);
        let lv = (((1.0 - frac) * 4.0).floor() as usize).min(3);
        let ch = if k % 2 == 1 { "·" } else { "•" };

        let ax_i = ta_pos.0.floor() as i32;
        let ay_i = ta_pos.1.floor() as i32;
        if ax_i >= 0 && ax_i < sky.width as i32 && ay_i >= 0 && ay_i < sky.height as i32 {
            let gx = sky.x + ax_i as u16;
            let gy = sky.y + ay_i as u16;
            let blocked = buf
                .cell((gx, gy))
                .map(|c| matches!(c.symbol(), "▓" | "▒"))
                .unwrap_or(true);
            if !blocked {
                if let Some(cell) = buf.cell_mut((gx, gy)) {
                    cell.set_symbol(ch)
                        .set_style(Style::default().fg(TRAIL_A[lv]).bg(BG));
                }
            }
        }

        let bx_i = tb_pos.0.floor() as i32;
        let by_i = tb_pos.1.floor() as i32;
        if bx_i >= 0 && bx_i < sky.width as i32 && by_i >= 0 && by_i < sky.height as i32 {
            let gx = sky.x + bx_i as u16;
            let gy = sky.y + by_i as u16;
            let blocked = buf
                .cell((gx, gy))
                .map(|c| c.symbol() == "▓")
                .unwrap_or(true);
            if !blocked {
                if let Some(cell) = buf.cell_mut((gx, gy)) {
                    cell.set_symbol(ch)
                        .set_style(Style::default().fg(TRAIL_B[lv]).bg(BG));
                }
            }
        }
    }

    // 3. Center-of-mass crosshair `+`
    let cm_x = sky.x + (cx.floor() as u16).min(sky.width.saturating_sub(1));
    let cm_y = sky.y + (cy.floor() as u16).min(sky.height.saturating_sub(1));
    if let Some(cell) = buf.cell_mut((cm_x, cm_y)) {
        cell.set_symbol("+").set_style(Style::default().fg(CM_COLOR).bg(BG));
    }

    // 4. Shaded solid star discs (farther star drawn first)
    let r_a = (2.1 * scale).max(1.10);
    let r_b = (1.3 * scale).max(0.78);
    let draw_disc = |buf: &mut Buffer, s: (f64, f64, f64), r: f64, grad: &[Color; 10]| {
        let y0 = (s.1 - r).floor() as i32;
        let y1 = (s.1 + r).ceil() as i32;
        let x0 = (s.0 - r * 2.0).floor() as i32;
        let x1 = (s.0 + r * 2.0).ceil() as i32;
        for yi in y0..=y1 {
            if yi < 0 || yi >= sky.height as i32 {
                continue;
            }
            let v = (yi as f64 + 0.5 - s.1) / r;
            for xi in x0..=x1 {
                if xi < 0 || xi >= sky.width as i32 {
                    continue;
                }
                let u = (xi as f64 + 0.5 - s.0) / (r * 2.0);
                let d = u * u + v * v;
                if d > 1.0 {
                    continue;
                }
                let l = (1.0 - d * 0.7 + (-u - v) * 0.15).clamp(0.0, 1.0);
                let idx = (5 + (l * 5.0).floor() as usize).min(9);
                if let Some(cell) = buf.cell_mut((sky.x + xi as u16, sky.y + yi as u16)) {
                    cell.set_symbol("█")
                        .set_style(Style::default().fg(grad[idx]).bg(BG));
                }
            }
        }
    };

    if a.2 < b.2 {
        draw_disc(buf, a, r_a, &STAR_A_GRAD);
        draw_disc(buf, b, r_b, &STAR_B_GRAD);
    } else {
        draw_disc(buf, b, r_b, &STAR_B_GRAD);
        draw_disc(buf, a, r_a, &STAR_A_GRAD);
    }

    let summary = format!(
        "TASKS {} ({} THR)  ·  {} RUN  ·  {} SLP",
        sys.tasks.total, sys.tasks.threads, sys.tasks.running, sys.tasks.sleeping
    );
    let sx = footer.x
        + footer
            .width
            .saturating_sub(summary.chars().count() as u16)
            / 2;
    write_str(buf, sx, footer.y, &summary, SILVER, false, footer);
}

fn draw_right_column(frame: &mut Frame, area: Rect, sys: &SysState) {
    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage(48),
            Constraint::Length(1),
            Constraint::Percentage(52),
        ])
        .split(area);

    draw_equalizer(frame, parts[0], sys);
    draw_mem_swap_graph(frame, parts[2], sys);
}

/// Full-width gradient CPU Spectrum analyzer with Y-axis scale.
fn draw_equalizer(frame: &mut Frame, area: Rect, sys: &SysState) {
    if area.width < 16 || area.height < 5 {
        return;
    }

    let buf = frame.buffer_mut();
    let samples: Vec<f64> = sys.cpu_spectrum.iter().copied().collect();
    let peak = samples.iter().copied().fold(0.0_f64, f64::max);
    let title = format!("CPU {:.1}% · PK {:.0}%", sys.cpu_pct, peak);
    draw_brackets_labeled(buf, area, TEAL, &title);

    let axis_w: u16 = 4; // "100 "
    let inner_x = area.x + 2 + axis_w;
    let inner_y = area.y + 1;
    let inner_w = area.width.saturating_sub(4 + axis_w) as usize;
    let inner_h = area.height.saturating_sub(2) as usize;
    if inner_w < 4 || inner_h < 2 {
        return;
    }

    // Subtle Y-axis labels (100 / 50 / 0)
    write_str(buf, area.x + 2, inner_y, "100", DIM_TEAL, false, area);
    if inner_h >= 4 {
        write_str(
            buf,
            area.x + 2,
            inner_y + (inner_h / 2) as u16,
            " 50",
            DIM_TEAL,
            false,
            area,
        );
    }
    write_str(
        buf,
        area.x + 2,
        inner_y + (inner_h - 1) as u16,
        "  0",
        DIM_TEAL,
        false,
        area,
    );

    let bars_fit = ((inner_w + 1) / 2).clamp(1, 32);
    let total_bars_w = bars_fit * 2 - 1;
    let start_x = inner_x + (inner_w.saturating_sub(total_bars_w) / 2) as u16;
    let blocks = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

    for slot in 0..bars_fit {
        let offset = bars_fit.saturating_sub(samples.len());
        let has_sample = slot >= offset;
        let val = if has_sample {
            samples.get(slot - offset).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        let is_peak_bar = has_sample && val >= 15.0 && (val - peak).abs() < 0.5;

        let total_eighths =
            ((val.clamp(0.0, 100.0) / 100.0) * (inner_h * 8) as f64).round() as usize;
        let x = start_x + (slot * 2) as u16;

        for row in 0..inner_h {
            let y = inner_y + (inner_h - 1 - row) as u16;
            let row_eighths = total_eighths.saturating_sub(row * 8).min(8);
            if row_eighths > 0 {
                // Vertical gradient: teal base -> cyan mid -> gold/red peaks
                let height_frac = (row as f64 + 1.0) / (inner_h as f64);
                let col = if val >= 92.0 && height_frac > 0.65 {
                    ERR_RED
                } else if is_peak_bar || (val >= 75.0 && height_frac > 0.65) {
                    GOLD
                } else if height_frac > 0.45 {
                    CYAN
                } else {
                    TEAL
                };
                let mut b = [0u8; 4];
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.set_symbol(blocks[row_eighths].encode_utf8(&mut b))
                        .set_style(Style::default().fg(col).bg(BG));
                }
            } else if row == 0 {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    let base_col = if has_sample { DIM_TEAL } else { DARK_LINE };
                    cell.set_symbol("▁")
                        .set_style(Style::default().fg(base_col).bg(BG));
                }
            }
        }
    }
}

/// Auto-ranged high-precision 8-level MEM waveform + dedicated SWAP telemetry bar.
fn draw_mem_swap_graph(frame: &mut Frame, area: Rect, sys: &SysState) {
    if area.width < 16 || area.height < 6 {
        return;
    }

    let buf = frame.buffer_mut();
    let title = format!(
        "MEM {}/{} ({:.0}%)",
        fmt_bytes_compact(sys.mem.ram_used),
        fmt_bytes_compact(sys.mem.ram_total),
        sys.mem_pct()
    );
    draw_brackets_labeled(buf, area, TEAL, &title);

    let axis_w: u16 = 4; // "65% "
    let inner_x = area.x + 2 + axis_w;
    let inner_y = area.y + 1;
    let inner_w = area.width.saturating_sub(4 + axis_w) as usize;
    // Reserve bottom interior row for dedicated SWAP bar
    let chart_h = area.height.saturating_sub(4) as usize;
    let swap_y = area.y + area.height.saturating_sub(2);
    if inner_w < 4 || chart_h < 2 {
        return;
    }

    let mem_pts: Vec<f64> = sys.mem_history.iter().copied().collect();
    // Auto-range tightly around MEM% (minimum 6% span) so live fluctuations stay vivid
    let (y_min, y_max) = if mem_pts.is_empty() {
        (0.0, 100.0)
    } else {
        let lo = mem_pts.iter().copied().fold(100.0_f64, f64::min);
        let hi = mem_pts.iter().copied().fold(0.0_f64, f64::max);
        let span = (hi - lo).max(6.0);
        let pad = span * 0.25;
        let low = (lo - pad).floor().clamp(0.0, 94.0);
        let high = (hi + pad).ceil().clamp(low + 6.0, 100.0);
        (low, high)
    };

    // Y-axis range labels
    write_str(
        buf,
        area.x + 2,
        inner_y,
        &format!("{:>2.0}%", y_max),
        DIM_TEAL,
        false,
        area,
    );
    write_str(
        buf,
        area.x + 2,
        inner_y + (chart_h - 1) as u16,
        &format!("{:>2.0}%", y_min),
        DIM_TEAL,
        false,
        area,
    );

    let blocks = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let mem_col = level_color(sys.mem_pct());
    let span = (y_max - y_min).max(1.0);

    for col in 0..inner_w {
        let val_opt = sample_series_at(&mem_pts, col, inner_w);
        let Some(val) = val_opt else {
            // Subtle empty baseline across waiting slots
            let y = inner_y + (chart_h - 1) as u16;
            if let Some(cell) = buf.cell_mut((inner_x + col as u16, y)) {
                cell.set_symbol("─")
                    .set_style(Style::default().fg(DARK_LINE).bg(BG));
            }
            continue;
        };

        let norm = ((val - y_min) / span).clamp(0.0, 1.0);
        let total_eighths = ((norm * (chart_h * 8) as f64).round() as usize).max(1);
        let top_row = (total_eighths.saturating_sub(1)) / 8;
        let is_latest = col + 1 == inner_w;

        for row in 0..chart_h {
            let y = inner_y + (chart_h - 1 - row) as u16;
            let row_eighths = total_eighths.saturating_sub(row * 8).min(8);
            if row_eighths == 0 {
                continue;
            }
            // Bright crest on the waveform top, glowing shaded gradient underneath
            let cell_col = if row == top_row {
                if is_latest {
                    WHITE
                } else {
                    mem_col
                }
            } else if row + 1 == top_row {
                TEAL
            } else {
                DARK_FILL
            };
            let mut b = [0u8; 4];
            if let Some(cell) = buf.cell_mut((inner_x + col as u16, y)) {
                cell.set_symbol(blocks[row_eighths].encode_utf8(&mut b))
                    .set_style(Style::default().fg(cell_col).bg(BG));
            }
        }
    }

    // Dedicated SWAP telemetry bar right below the MEM waveform
    let swp_pct = sys.swap_pct();
    let swp_col = if swp_pct >= 85.0 {
        ERR_RED
    } else if swp_pct >= 40.0 {
        GOLD
    } else if swp_pct > 0.5 {
        CYAN_SOFT
    } else {
        DIM_TEAL
    };
    let swp_val = if sys.mem.swap_total > 0 {
        format!(
            "{}/{}",
            fmt_bytes_compact(sys.mem.swap_used),
            fmt_bytes_compact(sys.mem.swap_total)
        )
    } else {
        "OFF".into()
    };
    let row_w = area.width.saturating_sub(4) as usize;
    let reserved = 4 + 1 + swp_val.len(); // "SWP " + " " + val
    let bar_w = row_w.saturating_sub(reserved).max(4);
    let filled = ((swp_pct / 100.0) * bar_w as f64).round() as usize;
    let empty = bar_w.saturating_sub(filled);

    let mut x = area.x + 2;
    write_str(buf, x, swap_y, "SWP ", DIM_TEAL, false, area);
    x += 4;
    if filled > 0 {
        write_str(buf, x, swap_y, &"▰".repeat(filled), swp_col, false, area);
        x += filled as u16;
    }
    if empty > 0 {
        write_str(buf, x, swap_y, &"▱".repeat(empty), DARK_LINE, false, area);
        x += empty as u16;
    }
    write_str(buf, x + 1, swap_y, &swp_val, SILVER, false, area);
}

fn sample_series_at(pts: &[f64], col: usize, width: usize) -> Option<f64> {
    if pts.is_empty() || width == 0 {
        return None;
    }
    if pts.len() <= width {
        let offset = width - pts.len();
        if col < offset {
            None
        } else {
            pts.get(col - offset).copied()
        }
    } else {
        let pos = (col as f64) * ((pts.len() - 1) as f64) / ((width - 1).max(1) as f64);
        let lo = pos.floor() as usize;
        let hi = (lo + 1).min(pts.len() - 1);
        let frac = pos - lo as f64;
        Some(pts[lo] * (1.0 - frac) + pts[hi] * frac)
    }
}

fn draw_process_table(frame: &mut Frame, area: Rect, sys: &SysState) {
    if area.height < 3 {
        return;
    }
    let sort_tag = match sys.sort_mode {
        SortMode::Cpu => "SORT: CPU%",
        SortMode::Mem => "SORT: MEM%",
    };

    let mut lines = Vec::with_capacity(area.height as usize);
    let hdr_left = format!(
        "{:>6} {:>5} {:>6} {:>7} {:<9} {:>4} {:>6} {:>6}  {}",
        "CPU%", "MEM%", "RES", "PID", "USER", "THR", "R/s", "W/s", "COMMAND"
    );
    let hdr_gap = (area.width as usize).saturating_sub(hdr_left.len() + sort_tag.len());
    lines.push(Line::from(vec![
        Span::styled(
            truncate_right(
                &hdr_left,
                (area.width as usize).saturating_sub(sort_tag.len() + 1),
            ),
            Style::default().fg(CYAN).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" ".repeat(hdr_gap)),
        Span::styled(sort_tag, Style::default().fg(DIM_TEAL)),
    ]));
    lines.push(Line::from(Span::styled(
        "─".repeat(area.width as usize),
        Style::default().fg(DARK_LINE),
    )));

    let max_rows = area.height.saturating_sub(2) as usize;
    let cmd_w = (area.width as usize).saturating_sub(58).max(8);

    for p in sys.procs.iter().take(max_rows) {
        let cpu_col = if p.cpu_pct >= 50.0 {
            GOLD
        } else if p.cpu_pct >= 5.0 {
            CYAN
        } else {
            SILVER
        };
        let mem_col = if p.mem_pct >= 25.0 {
            GOLD
        } else if p.mem_pct >= 5.0 {
            TEAL
        } else {
            SILVER
        };
        let r_str = p
            .read_bps
            .map(fmt_rate_compact)
            .unwrap_or_else(|| "?".into());
        let w_str = p
            .write_bps
            .map(fmt_rate_compact)
            .unwrap_or_else(|| "?".into());
        let user_t = truncate_right(&p.user, 9);
        let cmd_t = truncate_right(&p.command, cmd_w);
        let cmd_col = if p.state == 'R' || p.cpu_pct >= 5.0 {
            WHITE
        } else {
            SILVER
        };

        lines.push(Line::from(vec![
            Span::styled(format!("{:>5.1}%", p.cpu_pct), Style::default().fg(cpu_col)),
            Span::raw(" "),
            Span::styled(format!("{:>4.1}%", p.mem_pct), Style::default().fg(mem_col)),
            Span::raw(" "),
            Span::styled(
                format!("{:>6}", fmt_bytes_compact(p.res_bytes)),
                Style::default().fg(SILVER),
            ),
            Span::raw(" "),
            Span::styled(format!("{:>7}", p.pid), Style::default().fg(DIM_TEAL)),
            Span::raw(" "),
            Span::styled(format!("{user_t:<9}"), Style::default().fg(TEAL)),
            Span::raw(" "),
            Span::styled(format!("{:>4}", p.threads), Style::default().fg(DIM_TEAL)),
            Span::raw(" "),
            Span::styled(format!("{r_str:>6}"), Style::default().fg(DIM_TEAL)),
            Span::raw(" "),
            Span::styled(format!("{w_str:>6}"), Style::default().fg(DIM_TEAL)),
            Span::raw("  "),
            Span::styled(cmd_t, Style::default().fg(cmd_col)),
        ]));
    }

    frame.render_widget(Paragraph::new(lines).style(Style::default().bg(BG)), area);
}

fn paint_half_block(buf: &mut Buffer, x: u16, y: u16, top: Color, bot: Color) {
    let Some(cell) = buf.cell_mut((x, y)) else {
        return;
    };
    if top == BG && bot == BG {
        return;
    }
    if top == bot {
        cell.set_symbol("█").set_style(Style::default().fg(top).bg(BG));
    } else if top != BG && bot == BG {
        cell.set_symbol("▀").set_style(Style::default().fg(top).bg(BG));
    } else if top == BG && bot != BG {
        cell.set_symbol("▄").set_style(Style::default().fg(bot).bg(BG));
    } else {
        cell.set_symbol("▀").set_style(Style::default().fg(top).bg(bot));
    }
}

fn smoothstep(t: f64) -> f64 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn level_color(pct: f64) -> Color {
    if pct >= 90.0 {
        ERR_RED
    } else if pct >= 75.0 {
        GOLD
    } else {
        CYAN
    }
}

/// Corner brackets with a centered label neatly embedded in the bottom border.
fn draw_brackets_labeled(buf: &mut Buffer, rect: Rect, color: Color, label: &str) {
    if rect.width < 6 || rect.height < 3 {
        return;
    }
    let x0 = rect.x;
    let y0 = rect.y;
    let x1 = rect.x + rect.width - 1;
    let y1 = rect.y + rect.height - 1;
    let marks = [
        (x0, y0, "┌"),
        (x0 + 1, y0, "─"),
        (x1, y0, "┐"),
        (x1 - 1, y0, "─"),
        (x0, y1, "└"),
        (x0 + 1, y1, "─"),
        (x1, y1, "┘"),
        (x1 - 1, y1, "─"),
    ];
    for (x, y, sym) in marks {
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_symbol(sym).set_style(Style::default().fg(color).bg(BG));
        }
    }

    let max_lbl = rect.width.saturating_sub(6) as usize;
    if max_lbl >= 4 {
        let lbl = truncate_right(label, max_lbl);
        let lx = rect.x + rect.width.saturating_sub(lbl.chars().count() as u16) / 2;
        write_str(buf, lx, y1, &lbl, SILVER, false, rect);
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
                        cell.set_fg(GOLD);
                    }
                }
            }
        }
    }
}

fn write_str(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    s: &str,
    color: Color,
    bold: bool,
    bounds: Rect,
) {
    let mut style = Style::default().fg(color).bg(BG);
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
