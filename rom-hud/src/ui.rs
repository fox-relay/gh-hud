use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::Marker;
use ratatui::text::{Line, Span};
use ratatui::widgets::canvas::{Canvas, Line as CanvasLine};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use crate::telemetry::{
    fmt_bytes_short, fmt_clock, fmt_commas, fmt_eta, fmt_gib_num, AppState, BuildStatus,
};

const BG: Color = Color::Rgb(10, 11, 13);
const FG: Color = Color::Rgb(226, 228, 233);
const SILVER: Color = Color::Rgb(170, 175, 184);
const DIM: Color = Color::Rgb(108, 114, 124);
const RULE: Color = Color::Rgb(50, 55, 65);
const CHROME: Color = Color::Rgb(78, 84, 96);
const ACCENT: Color = Color::Rgb(232, 122, 62);
const ACCENT_DIM: Color = Color::Rgb(120, 62, 32);
const ERR_RED: Color = Color::Rgb(235, 87, 87);
const ERR_BG: Color = Color::Rgb(62, 18, 20);
const OK_GREEN: Color = Color::Rgb(142, 192, 156);

pub fn render(frame: &mut Frame, app: &AppState, assemble: Option<f64>, bar_scale: f64) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(BG)), area);

    if area.width < 44 || area.height < 16 {
        let msg = Paragraph::new(format!(
            "{}  //  {:.1}%  ({}/{})",
            app.status.label(),
            app.compile_percent(),
            app.current,
            app.total,
        ))
        .style(Style::default().fg(FG).bg(BG));
        frame.render_widget(msg, area);
        return;
    }

    // Block 0 (0.0..1.0): Outer tactical frame illuminates smoothly
    let frame_alpha = assemble.map(smoothstep).unwrap_or(1.0);
    if frame_alpha > 0.01 {
        draw_outer_chrome(frame.buffer_mut(), area, frame_alpha);
    }

    let pad_x = if area.width >= 100 { 6 } else { 3 };
    let pad_y = if area.height >= 30 { 3 } else { 2 };
    let inner = Rect {
        x: area.x + pad_x,
        y: area.y + pad_y,
        width: area.width.saturating_sub(pad_x * 2),
        height: area.height.saturating_sub(pad_y * 2),
    };

    // Adaptive vertical layout so 24-row terminals and tall ultrawides both look sharp
    let compact = inner.height < 28;
    let top_h = if compact { 9 } else { 11 };
    let gap = if inner.height >= 32 { 2 } else if compact { 0 } else { 1 };

    let v_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(top_h),
            Constraint::Length(gap),
            Constraint::Length(7),
            Constraint::Length(gap),
            Constraint::Min(5),
        ])
        .split(inner);

    let top_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(52),
            Constraint::Min(4),
            Constraint::Percentage(36),
        ])
        .split(v_chunks[0]);

    // Block 1 (1.0..2.0): SYS // RESOURCE METRICS
    if assemble.map(|p| p >= 1.0).unwrap_or(true) {
        draw_sys_metrics(frame, top_cols[0], app, compact);
        if let Some(p) = assemble.filter(|&p| p < 2.0) {
            wipe_block(frame.buffer_mut(), top_cols[0], p - 1.0);
        }
    }

    // Block 2 (2.0..3.0): COMPILER TARGET
    if assemble.map(|p| p >= 2.0).unwrap_or(true) {
        draw_compiler_target(frame, top_cols[2], app);
        if let Some(p) = assemble.filter(|&p| p < 3.0) {
            let wipe_rect = Rect {
                height: top_cols[2].height.min(7),
                ..top_cols[2]
            };
            wipe_block(frame.buffer_mut(), wipe_rect, p - 2.0);
        }
    }

    // Block 3 (3.0..4.0): Center BUILD // XX.X% Hero
    if assemble.map(|p| p >= 3.0).unwrap_or(true) {
        draw_center_hero(frame, v_chunks[2], app, bar_scale);
        if let Some(p) = assemble.filter(|&p| p < 4.0) {
            let left = v_chunks[2].x.saturating_sub(2).max(area.x + 2);
            let right = (v_chunks[2].x + v_chunks[2].width + 2)
                .min(area.x + area.width.saturating_sub(2));
            let wipe_rect = Rect {
                x: left,
                y: v_chunks[2].y,
                width: right.saturating_sub(left),
                height: v_chunks[2].height.min(7),
            };
            wipe_block(frame.buffer_mut(), wipe_rect, p - 3.0);
        }
    }

    // Block 4 (4.0..5.0): TERMINAL // BUILD STREAM
    if assemble.map(|p| p >= 4.0).unwrap_or(true) {
        draw_build_stream(frame, v_chunks[4], app);
        if let Some(p) = assemble.filter(|&p| p < 5.0) {
            wipe_block(frame.buffer_mut(), v_chunks[4], p - 4.0);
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

/// Reveals a single HUD block smoothly from top to bottom with an amber leading edge.
fn wipe_block(buf: &mut Buffer, rect: Rect, t: f64) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let eased = smoothstep(t);
    let frontier = (eased * rect.height as f64).floor() as u16;

    for dy in 0..rect.height {
        let y = rect.y + dy;
        if dy > frontier {
            for x in rect.x..rect.x + rect.width {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.set_symbol(" ").set_style(Style::default().bg(BG));
                }
            }
        } else if dy == frontier && t < 0.96 {
            for x in rect.x..rect.x + rect.width {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    if cell.symbol() != " " {
                        cell.set_fg(ACCENT);
                    }
                }
            }
        }
    }
}

fn set_cell(buf: &mut Buffer, x: u16, y: u16, sym: &str, fg: Color) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_symbol(sym).set_style(Style::default().fg(fg).bg(BG));
    }
}

fn draw_outer_chrome(buf: &mut Buffer, area: Rect, alpha: f64) {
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
    let half_h = (area.height / 6).clamp(3, 7);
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

fn draw_section_header(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    right_badge: Option<(String, Color)>,
) {
    let mut spans = vec![Span::styled(
        title.to_string(),
        Style::default().fg(FG).add_modifier(Modifier::BOLD),
    )];
    if let Some((badge, col)) = right_badge {
        let used = title.chars().count() + badge.chars().count();
        let pad = (area.width as usize).saturating_sub(used);
        if pad > 1 {
            spans.push(Span::raw(" ".repeat(pad)));
            spans.push(Span::styled(badge, Style::default().fg(col)));
        }
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(BG)),
        Rect { height: 1, ..area },
    );

    if area.height >= 2 {
        let line = "─".repeat(area.width as usize);
        frame.render_widget(
            Paragraph::new(line).style(Style::default().fg(RULE).bg(BG)),
            Rect {
                y: area.y + 1,
                height: 1,
                ..area
            },
        );
    }
}

fn draw_sys_metrics(frame: &mut Frame, area: Rect, app: &AppState, compact: bool) {
    let psi = app.effective_psi();
    let psi_badge = psi.map(|p| {
        let col = if p >= 60.0 {
            ERR_RED
        } else if p >= 25.0 {
            ACCENT
        } else {
            DIM
        };
        (format!("PSI {:.0}%", p), col)
    });
    draw_section_header(frame, area, "SYS // RESOURCE METRICS", psi_badge);

    let graph_h = if compact { 3 } else { 5 };
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),       // Header + rule
            Constraint::Length(graph_h), // 2x4 Braille CPU trace (0-100%)
            Constraint::Length(1),       // CPU + RAM
            Constraint::Length(1),       // SWAP + DISK
            Constraint::Length(1),       // Tick ruler
            Constraint::Length(1),       // HOST + CG + TOP
            Constraint::Min(0),
        ])
        .split(area);

    // Fixed 0..100% vertical scale; starts from right edge at exact live load once graph activates
    let samples: Vec<f64> = app.cpu_history.iter().copied().collect();
    let max_x = 63.0_f64;
    let canvas = Canvas::default()
        .background_color(BG)
        .marker(Marker::Braille)
        .x_bounds([0.0, max_x])
        .y_bounds([0.0, 100.0])
        .paint(|ctx| {
            ctx.draw(&CanvasLine {
                x1: 0.0,
                y1: 0.0,
                x2: max_x,
                y2: 0.0,
                color: RULE,
            });
            ctx.draw(&CanvasLine {
                x1: 0.0,
                y1: 0.0,
                x2: 0.0,
                y2: 100.0,
                color: RULE,
            });
            if samples.len() == 1 {
                let y = samples[0].clamp(0.0, 100.0);
                ctx.draw(&CanvasLine {
                    x1: max_x - 1.0,
                    y1: y,
                    x2: max_x,
                    y2: y,
                    color: FG,
                });
            } else if samples.len() >= 2 {
                let offset = max_x - (samples.len() - 1) as f64;
                for (i, pair) in samples.windows(2).enumerate() {
                    ctx.draw(&CanvasLine {
                        x1: offset + i as f64,
                        y1: pair[0].clamp(0.0, 100.0),
                        x2: offset + (i + 1) as f64,
                        y2: pair[1].clamp(0.0, 100.0),
                        color: FG,
                    });
                }
            }
        });
    frame.render_widget(canvas, rows[1]);

    let ram_str = if app.mem.ram_total > 0 {
        format!(
            "{} / {} GB",
            fmt_gib_num(app.mem.ram_used),
            fmt_gib_num(app.mem.ram_total)
        )
    } else {
        "--".into()
    };
    let line1 = Line::from(vec![
        Span::styled("CPU: ", Style::default().fg(DIM)),
        Span::styled(format!("{:>5.1}%", app.cpu_pct), Style::default().fg(FG)),
        Span::raw("   "),
        Span::styled("RAM: ", Style::default().fg(DIM)),
        Span::styled(ram_str, Style::default().fg(FG)),
    ]);
    frame.render_widget(Paragraph::new(line1).style(Style::default().bg(BG)), rows[2]);

    let swap_str = if app.mem.swap_total > 0 {
        format!(
            "{} / {} GB",
            fmt_gib_num(app.mem.swap_used),
            fmt_gib_num(app.mem.swap_total)
        )
    } else {
        "0.0 / 0.0 GB".into()
    };
    let disk_str = if app.disk.total > 0 {
        format!(
            "{} / {} GB",
            fmt_gib_num(app.disk.used),
            fmt_gib_num(app.disk.total)
        )
    } else {
        "--".into()
    };
    let disk_col = if app.disk.total > 0 && app.disk.free < 10 * 1024 * 1024 * 1024 {
        ACCENT
    } else {
        SILVER
    };
    let line2 = Line::from(vec![
        Span::styled("SWAP: ", Style::default().fg(DIM)),
        Span::styled(swap_str, Style::default().fg(SILVER)),
        Span::raw("   "),
        Span::styled("DISK: ", Style::default().fg(DIM)),
        Span::styled(disk_str, Style::default().fg(disk_col)),
    ]);
    frame.render_widget(Paragraph::new(line2).style(Style::default().bg(BG)), rows[3]);

    let ticks: String = (0..rows[4].width)
        .map(|i| if i % 8 == 0 { '│' } else if i % 2 == 0 { '╷' } else { '╵' })
        .collect();
    frame.render_widget(
        Paragraph::new(ticks).style(Style::default().fg(RULE).bg(BG)),
        rows[4],
    );

    let mut foot_parts = vec![format!("HOST: {}", app.host)];
    if let (Some(cu), Some(ch)) = (app.mem.cg_used, app.mem.cg_high) {
        foot_parts.push(format!("CG {}/{}G", fmt_gib_num(cu), fmt_gib_num(ch)));
    }
    if let Some(top) = &app.mem_guard.top_proc {
        foot_parts.push(format!("TOP {top}"));
    }
    let foot = truncate_right(&foot_parts.join("  ·  "), rows[5].width as usize);
    frame.render_widget(
        Paragraph::new(foot).style(Style::default().fg(DIM).bg(BG)),
        rows[5],
    );
}

fn draw_compiler_target(frame: &mut Frame, area: Rect, app: &AppState) {
    draw_section_header(frame, area, "COMPILER TARGET", None);

    let body = Rect {
        y: area.y + 2,
        height: area.height.saturating_sub(2),
        ..area
    };
    let val_w = body.width.saturating_sub(11) as usize;

    let has_kill = app.mem_guard.kill_alert.is_some();
    let (dot_sym, dot_col, label_text, label_col) = if has_kill && app.status == BuildStatus::Failed
    {
        if app.blink_on() {
            ("● ", ERR_RED, "OOM KILLED (137)", ERR_RED)
        } else {
            ("○ ", ERR_RED, "OOM KILLED (137)", ERR_RED)
        }
    } else if app.status.is_working() {
        if app.blink_on() {
            ("● ", ACCENT, app.status.label(), FG)
        } else {
            ("○ ", ACCENT_DIM, app.status.label(), SILVER)
        }
    } else {
        match app.status {
            BuildStatus::Complete => ("● ", OK_GREEN, app.status.label(), OK_GREEN),
            BuildStatus::Failed => ("● ", ERR_RED, app.status.label(), ERR_RED),
            BuildStatus::Paused => ("● ", ACCENT_DIM, app.status.label(), SILVER),
            _ => ("○ ", DIM, app.status.label(), DIM),
        }
    };

    let mut lines = vec![
        kv_line("TARGET:", &truncate_right(&app.target, val_w), FG),
        kv_line("PLATFORM:", &truncate_right(&app.platform, val_w), SILVER),
        kv_line("NODE:", &truncate_right(&app.stage_label, val_w), SILVER),
        Line::from(vec![
            Span::styled(format!("{:<10}", "STATUS:"), Style::default().fg(DIM)),
            Span::styled(dot_sym, Style::default().fg(dot_col)),
            Span::styled(
                label_text,
                Style::default().fg(label_col).add_modifier(Modifier::BOLD),
            ),
        ]),
    ];

    if let Some(prev) = app.prev_total_secs {
        let total_secs = prev + app.elapsed_secs as u64;
        lines.push(kv_line("CUMUL:", &fmt_eta(total_secs), DIM));
    }

    frame.render_widget(Paragraph::new(lines).style(Style::default().bg(BG)), body);
}

fn kv_line(key: &str, val: &str, val_color: Color) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{key:<10}"), Style::default().fg(DIM)),
        Span::styled(val.to_string(), Style::default().fg(val_color)),
    ])
}

fn draw_center_hero(frame: &mut Frame, area: Rect, app: &AppState, bar_scale: f64) {
    let hero_w = ((area.width as f64 * 0.84) as u16).clamp(38, area.width);
    let hero_x = area.x + (area.width.saturating_sub(hero_w)) / 2;
    let hero = Rect {
        x: hero_x,
        y: area.y,
        width: hero_w,
        height: area.height.min(7),
    };

    let frame_right = frame.area().x + frame.area().width;
    let buf = frame.buffer_mut();
    let x0 = hero.x;
    let x1 = hero.x + hero.width.saturating_sub(1);
    let y0 = hero.y;
    let y1 = hero.y + hero.height.saturating_sub(1);
    set_cell(buf, x0, y0, "┌", CHROME);
    set_cell(buf, x1, y0, "┐", CHROME);
    set_cell(buf, x0, y1, "└", CHROME);
    set_cell(buf, x1, y1, "┘", CHROME);
    let bar_y = y0 + 3;
    if x0 >= 2 {
        set_cell(buf, x0 - 2, bar_y, "+", CHROME);
    }
    if x1 + 2 < frame_right {
        set_cell(buf, x1 + 2, bar_y, "+", CHROME);
    }
    set_cell(buf, x0, bar_y, "│", RULE);
    set_cell(buf, x1, bar_y, "│", RULE);

    let inner = Rect {
        x: hero.x + 2,
        y: hero.y + 1,
        width: hero.width.saturating_sub(4),
        height: hero.height.saturating_sub(2),
    };
    let bar_w = inner.width as usize;

    let is_analysis = app.status == BuildStatus::Analyzing;
    let scale = bar_scale.clamp(0.0, 1.0);
    let pct = (app.compile_percent() * scale).clamp(0.0, 100.0);
    let display_cur = if scale < 0.999 {
        (app.current as f64 * scale).round() as u64
    } else {
        app.current
    };

    let title = if is_analysis {
        Line::from(vec![
            Span::styled("SOONG ", Style::default().fg(FG).add_modifier(Modifier::BOLD)),
            Span::styled("// ", Style::default().fg(DIM)),
            Span::styled(
                format!("ANALYZING [{}/{}]", app.analysis_current, app.analysis_total),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
        ])
    } else if app.total > 0 {
        Line::from(vec![
            Span::styled("BUILD ", Style::default().fg(FG).add_modifier(Modifier::BOLD)),
            Span::styled("// ", Style::default().fg(DIM)),
            Span::styled(
                format!("{pct:.1}%"),
                Style::default().fg(FG).add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        Line::from(vec![
            Span::styled("BUILD ", Style::default().fg(FG).add_modifier(Modifier::BOLD)),
            Span::styled("// ", Style::default().fg(DIM)),
            Span::styled(
                app.status.label(),
                Style::default().fg(SILVER).add_modifier(Modifier::BOLD),
            ),
        ])
    };
    frame.render_widget(
        Paragraph::new(title).style(Style::default().bg(BG)),
        Rect { height: 1, ..inner },
    );

    let bar_line = if is_analysis || (app.total == 0 && app.status.is_working()) {
        if scale < 0.01 {
            Line::from(Span::styled("─".repeat(bar_w), Style::default().fg(RULE)))
        } else {
            let seg = 8usize.min(bar_w);
            let travel = bar_w.saturating_sub(seg).max(1);
            let pos = ((app.tick_count as usize) * 3) % (travel * 2);
            let left = if pos <= travel { pos } else { travel * 2 - pos };
            let right = bar_w.saturating_sub(left + seg);
            Line::from(vec![
                Span::styled("─".repeat(left), Style::default().fg(RULE)),
                Span::styled("▌".repeat(seg), Style::default().fg(ACCENT)),
                Span::styled("─".repeat(right), Style::default().fg(RULE)),
            ])
        }
    } else {
        let filled = ((bar_w as f64 * pct / 100.0).round() as usize).min(bar_w);
        let tip = if filled > 0 && (app.status != BuildStatus::Complete || scale < 0.999) {
            filled.min(5)
        } else {
            0
        };
        let solid = filled.saturating_sub(tip);
        let empty = bar_w.saturating_sub(filled);
        let tip_col = if app.status.is_working() && !app.blink_on() {
            Color::Rgb(204, 102, 48)
        } else {
            ACCENT
        };
        Line::from(vec![
            Span::styled("▌".repeat(solid), Style::default().fg(FG)),
            Span::styled("▌".repeat(tip), Style::default().fg(tip_col)),
            Span::styled("─".repeat(empty), Style::default().fg(RULE)),
        ])
    };
    frame.render_widget(
        Paragraph::new(bar_line).style(Style::default().bg(BG)),
        Rect {
            y: inner.y + 2,
            height: 1,
            ..inner
        },
    );

    let eta_str = app.eta_secs.map(fmt_eta).unwrap_or_else(|| "--:--".into());
    let rate_str = app
        .rate_per_min
        .map(|r| format!("{r:.0}/m"))
        .unwrap_or_else(|| "--".into());
    let stage_str = if is_analysis {
        format!(
            "SOONG BOOTSTRAP [{}/{}]",
            app.analysis_current, app.analysis_total
        )
    } else if app.total > 0 {
        format!(
            "[{}/{}] {}",
            fmt_commas(display_cur),
            fmt_commas(app.total),
            app.status.label()
        )
    } else {
        app.status.label().to_string()
    };

    let sep = if inner.width < 82 { " │ " } else { "  │  " };
    let meta = Line::from(vec![
        Span::styled("ELAPSED: ", Style::default().fg(DIM)),
        Span::styled(fmt_clock(app.elapsed_secs), Style::default().fg(SILVER)),
        Span::styled(sep, Style::default().fg(RULE)),
        Span::styled("ETA: ", Style::default().fg(DIM)),
        Span::styled(eta_str, Style::default().fg(SILVER)),
        Span::styled(sep, Style::default().fg(RULE)),
        Span::styled("RATE: ", Style::default().fg(DIM)),
        Span::styled(rate_str, Style::default().fg(SILVER)),
        Span::styled(sep, Style::default().fg(RULE)),
        Span::styled("STAGE: ", Style::default().fg(DIM)),
        Span::styled(stage_str, Style::default().fg(FG)),
    ]);
    frame.render_widget(
        Paragraph::new(meta).style(Style::default().bg(BG)),
        Rect {
            y: inner.y + 4,
            height: 1,
            ..inner
        },
    );
}

fn draw_build_stream(frame: &mut Frame, area: Rect, app: &AppState) {
    let badge = if app.mem_guard.kill_alert.is_some() {
        Some(("!!! MEM-GUARD KILL".into(), ERR_RED))
    } else if let Some((zip_name, zip_size)) = &app.package_zip {
        Some((
            format!("PKG: {} ({})", zip_name, fmt_bytes_short(*zip_size)),
            OK_GREEN,
        ))
    } else {
        Some((
            format!("{} ERR  ·  {} WARN", app.errors, app.warnings),
            if app.errors > 0 { ERR_RED } else { DIM },
        ))
    };
    draw_section_header(frame, area, "TERMINAL // BUILD STREAM", badge);

    let body = Rect {
        y: area.y + 2,
        height: area.height.saturating_sub(2),
        ..area
    };
    let max_rows = body.height as usize;
    let line_max = body.width.saturating_sub(2) as usize;
    let mut lines = Vec::new();

    let alert_rows = if let Some(alert) = &app.mem_guard.kill_alert {
        lines.push(Line::from(Span::styled(
            format!(
                " {} ",
                truncate_right(alert, body.width.saturating_sub(2) as usize)
            ),
            Style::default()
                .fg(FG)
                .bg(ERR_BG)
                .add_modifier(Modifier::BOLD),
        )));
        1
    } else {
        0
    };

    let log_slots = max_rows.saturating_sub(alert_rows);
    let start = app.log_lines.len().saturating_sub(log_slots);
    for l in &app.log_lines[start..] {
        let lower = l.to_ascii_lowercase();
        let col = if lower.contains("memory stall") {
            ACCENT
        } else if lower.contains("error:") || l.starts_with("FAILED:") {
            ERR_RED
        } else if lower.contains("warning:") {
            ACCENT
        } else {
            SILVER
        };
        lines.push(Line::from(vec![
            Span::styled("> ", Style::default().fg(DIM)),
            Span::styled(truncate_right(l, line_max), Style::default().fg(col)),
        ]));
    }
    while lines.len() < max_rows {
        lines.push(Line::from(Span::styled("> ", Style::default().fg(RULE))));
    }

    frame.render_widget(Paragraph::new(lines).style(Style::default().bg(BG)), body);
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
