use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::Frame;

const BG_RGB: (u8, u8, u8) = (4, 10, 13);
const BG: Color = Color::Rgb(4, 10, 13);
const ART_RGB: (u8, u8, u8) = (176, 238, 240);
const CYAN_RGB: (u8, u8, u8) = (56, 244, 232);
const GOLD_RGB: (u8, u8, u8) = (242, 188, 76);
const TEAL_RGB: (u8, u8, u8) = (26, 152, 162);
const DIM_RGB: (u8, u8, u8) = (74, 132, 140);
const DARK_RGB: (u8, u8, u8) = (16, 48, 56);

pub const REVEAL_SECS: f64 = 1.40;
pub const HOLD_SECS: f64 = 1.00;
pub const FADE_OUT_SECS: f64 = 0.85;
pub const ASSEMBLE_SECS: f64 = 5.00; // 5 HUD blocks placed slowly (1.0s each)

const PORTRAIT_END: f64 = REVEAL_SECS + HOLD_SECS + FADE_OUT_SECS;
const TOTAL_SECS: f64 = PORTRAIT_END + ASSEMBLE_SECS;

const ART: &[&str] = &[
    "⣇⣿⠘⣿⣿⣿⡿⡿⣟⣟⢟⢟⢝⠵⡝⣿⡿⢂⣼⣿⣷⣌⠩⡫⡻⣝⠹⢿⣿⣷",
    "⡆⣿⣆⠱⣝⡵⣝⢅⠙⣿⢕⢕⢕⢕⢝⣥⢒⠅⣿⣿⣿⡿⣳⣌⠪⡪⣡⢑⢝⣇",
    "⡆⣿⣿⣦⠹⣳⣳⣕⢅⠈⢗⢕⢕⢕⢕⢕⢈⢆⠟⠋⠉⠁⠉⠉⠁⠈⠼⢐⢕⢽",
    "⡗⢰⣶⣶⣦⣝⢝⢕⢕⠅⡆⢕⢕⢕⢕⢕⣴⠏⣠⡶⠛⡉⡉⡛⢶⣦⡀⠐⣕⢕",
    "⡝⡄⢻⢟⣿⣿⣷⣕⣕⣅⣿⣔⣕⣵⣵⣿⣿⢠⣿⢠⣮⡈⣌⠨⠅⠹⣷⡀⢱⢕",
    "⡝⡵⠟⠈⢀⣀⣀⡀⠉⢿⣿⣿⣿⣿⣿⣿⣿⣼⣿⢈⡋⠴⢿⡟⣡⡇⣿⡇⡀⢕",
    "⡝⠁⣠⣾⠟⡉⡉⡉⠻⣦⣻⣿⣿⣿⣿⣿⣿⣿⣿⣧⠸⣿⣦⣥⣿⡇⡿⣰⢗⢄",
    "⠁⢰⣿⡏⣴⣌⠈⣌⠡⠈⢻⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣬⣉⣉⣁⣄⢖⢕⢕⢕",
    "⡀⢻⣿⡇⢙⠁⠴⢿⡟⣡⡆⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣷⣵⣵⣿",
    "⡻⣄⣻⣿⣌⠘⢿⣷⣥⣿⠇⣿⣿⣿⣿⣿⣿⠛⠻⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿",
    "⣷⢄⠻⣿⣟⠿⠦⠍⠉⣡⣾⣿⣿⣿⣿⣿⣿⢸⣿⣦⠙⣿⣿⣿⣿⣿⣿⣿⣿⠟",
    "⡕⡑⣑⣈⣻⢗⢟⢞⢝⣻⣿⣿⣿⣿⣿⣿⣿⠸⣿⠿⠃⣿⣿⣿⣿⣿⣿⡿⠁⣠",
    "⡝⡵⡈⢟⢕⢕⢕⢕⣵⣿⣿⣿⣿⣿⣿⣿⣿⣿⣶⣶⣿⣿⣿⣿⣿⠿⠋⣀⣈⠙",
    "⡝⡵⡕⡀⠑⠳⠿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⠿⠛⢉⡠⡲⡫⡪⡪⡣",
];

#[derive(Clone, Copy)]
pub enum IntroPhase {
    Portrait,
    /// Progress across the 5 HUD blocks (0.0..=5.0) over 5 seconds.
    Assemble(f64),
    Done,
}

pub struct IntroState {
    started: Instant,
    enabled: bool,
}

impl IntroState {
    pub fn new(enabled: bool) -> Self {
        Self {
            started: Instant::now(),
            enabled,
        }
    }

    pub fn phase(&self) -> IntroPhase {
        if !self.enabled {
            return IntroPhase::Done;
        }
        let e = self.elapsed();
        if e < PORTRAIT_END {
            IntroPhase::Portrait
        } else if e < TOTAL_SECS {
            let norm = ((e - PORTRAIT_END) / ASSEMBLE_SECS).clamp(0.0, 1.0);
            IntroPhase::Assemble(norm * 5.0)
        } else {
            IntroPhase::Done
        }
    }

    pub fn skip(&mut self) {
        self.enabled = false;
    }

    pub fn elapsed(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}

pub fn render_portrait(frame: &mut Frame, intro: &IntroState, hostname: &str) {
    let area = frame.area();
    let elapsed = intro.elapsed();
    let buf = frame.buffer_mut();

    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ").set_style(Style::default().bg(BG));
            }
        }
    }

    let alpha = if elapsed <= REVEAL_SECS + HOLD_SECS {
        1.0
    } else {
        let t = ((elapsed - (REVEAL_SECS + HOLD_SECS)) / FADE_OUT_SECS).clamp(0.0, 1.0);
        let smooth = t * t * (3.0 - 2.0 * t);
        1.0 - smooth
    };

    draw_corner_marks(buf, area, lerp_rgb(BG_RGB, TEAL_RGB, alpha));

    let art_h = ART.len() as u16;
    let art_w = ART[0].chars().count() as u16;
    let start_x = area.x + area.width.saturating_sub(art_w) / 2;
    let footer_h = if area.height >= art_h + 4 { 3 } else { 0 };
    let start_y = area.y + area.height.saturating_sub(art_h + footer_h) / 2;

    let reveal = (elapsed / REVEAL_SECS).clamp(0.0, 1.0);
    let visible_rows = (reveal * art_h as f64).ceil() as usize;

    for (row_idx, line) in ART.iter().enumerate() {
        if row_idx >= visible_rows {
            break;
        }
        let y = start_y + row_idx as u16;
        if y >= area.y + area.height {
            break;
        }

        let base_rgb = if reveal < 1.0 && row_idx + 1 == visible_rows {
            CYAN_RGB
        } else if reveal < 1.0 && row_idx + 2 == visible_rows {
            GOLD_RGB
        } else {
            ART_RGB
        };
        let row_color = lerp_rgb(BG_RGB, base_rgb, alpha);

        for (col_idx, ch) in line.chars().enumerate() {
            let x = start_x + col_idx as u16;
            if x >= area.x + area.width {
                break;
            }
            if let Some(cell) = buf.cell_mut((x, y)) {
                let mut sym_buf = [0u8; 4];
                cell.set_symbol(ch.encode_utf8(&mut sym_buf))
                    .set_style(Style::default().fg(row_color).bg(BG));
            }
        }
    }

    let label_y = start_y + art_h + 1;
    if footer_h > 0 && label_y + 1 < area.y + area.height {
        let status_txt = if reveal < 1.0 {
            format!("SYS-HUD // LINKING  ·  {}", hostname)
        } else {
            format!("SYS-HUD // ONLINE  ·  {}", hostname)
        };
        let txt_x = area.x + area.width.saturating_sub(status_txt.chars().count() as u16) / 2;
        write_str(
            buf,
            txt_x,
            label_y,
            &status_txt,
            lerp_rgb(BG_RGB, DIM_RGB, alpha),
            area,
        );

        let bar_w = (art_w + 8).min(area.width.saturating_sub(6)) as usize;
        let bar_x = area.x + area.width.saturating_sub(bar_w as u16) / 2;
        let load_frac = (elapsed / (REVEAL_SECS + HOLD_SECS)).clamp(0.0, 1.0);
        let filled = (load_frac * bar_w as f64).round() as usize;
        for i in 0..bar_w {
            let (sym, rgb) = if i < filled {
                ("─", if i + 3 >= filled { GOLD_RGB } else { CYAN_RGB })
            } else {
                ("─", DARK_RGB)
            };
            if let Some(cell) = buf.cell_mut((bar_x + i as u16, label_y + 1)) {
                cell.set_symbol(sym)
                    .set_style(Style::default().fg(lerp_rgb(BG_RGB, rgb, alpha)).bg(BG));
            }
        }
    }
}

fn lerp_rgb(from: (u8, u8, u8), to: (u8, u8, u8), t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    let r = (from.0 as f64 + (to.0 as f64 - from.0 as f64) * t).round() as u8;
    let g = (from.1 as f64 + (to.1 as f64 - from.1 as f64) * t).round() as u8;
    let b = (from.2 as f64 + (to.2 as f64 - from.2 as f64) * t).round() as u8;
    Color::Rgb(r, g, b)
}

fn draw_corner_marks(buf: &mut Buffer, area: Rect, color: Color) {
    if area.width < 10 || area.height < 6 {
        return;
    }
    let x0 = area.x + 1;
    let y0 = area.y + 1;
    let x1 = area.x + area.width.saturating_sub(2);
    let y1 = area.y + area.height.saturating_sub(2);
    for &(cx, cy) in &[(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
        if let Some(cell) = buf.cell_mut((cx, cy)) {
            cell.set_symbol("+")
                .set_style(Style::default().fg(color).bg(BG).add_modifier(Modifier::BOLD));
        }
    }
}

fn write_str(buf: &mut Buffer, x: u16, y: u16, s: &str, color: Color, area: Rect) {
    for (i, ch) in s.chars().enumerate() {
        let px = x + i as u16;
        if px >= area.x + area.width {
            break;
        }
        if let Some(cell) = buf.cell_mut((px, y)) {
            let mut b = [0u8; 4];
            cell.set_symbol(ch.encode_utf8(&mut b))
                .set_style(Style::default().fg(color).bg(BG));
        }
    }
}
