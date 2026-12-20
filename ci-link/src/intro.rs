use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::Frame;

const BG_RGB: (u8, u8, u8) = (10, 11, 13);
const BG: Color = Color::Rgb(10, 11, 13);
const ART_RGB: (u8, u8, u8) = (220, 224, 232);
const ACCENT_RGB: (u8, u8, u8) = (232, 122, 62);
const CHROME_RGB: (u8, u8, u8) = (78, 84, 96);
const RULE_RGB: (u8, u8, u8) = (50, 55, 65);
const DIM_RGB: (u8, u8, u8) = (114, 120, 132);

pub const REVEAL_SECS: f64 = 2.40;
pub const HOLD_SECS: f64 = 2.20;
pub const FADE_OUT_SECS: f64 = 1.60;
pub const MENU_ASSEMBLE_SECS: f64 = 2.20;

const PORTRAIT_END: f64 = REVEAL_SECS + HOLD_SECS + FADE_OUT_SECS; // 6.20s smooth intro
const TOTAL_SECS: f64 = PORTRAIT_END + MENU_ASSEMBLE_SECS;         // 8.40s total

const ART: &[&str] = &[
    "⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⢸⣿⣿⣷⣜⢿⣧⠻⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣷⡄⠻⣿⣿⣿⣿⣦⠄⠄",
    "⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⡇⣿⣿⣿⣿⣮⡻⣷⡙⢿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⡿⣿⣿⣆⠙⣿⣿⣿⣿⣧⠄",
    "⣿⣿⣿⣿⣿⣿⣿⣿⣿⠏⣿⣿⣿⣿⣿⣿⣧⢸⣿⣿⣿⡘⢿⣮⡛⣷⡙⢿⣿⡏⢻⣿⣿⣿⣧⠙⢿⣿⣿⣷⠘⢿⣿⣆⢿⣿⣿⣿⣿⣆",
    "⣿⣿⣿⣿⣿⣿⣿⣿⡿⠐⣿⣿⣿⣿⣿⣿⠃⠄⢣⠻⣿⣧⠄⠙⢷⡀⠙⢦⡙⢿⡄⠹⣿⣿⣿⣇⠄⠻⣿⣿⣇⠈⢻⣿⡎⢿⣿⣿⣿⣿",
    "⣿⣿⣿⣿⣿⣿⣿⣿⡇⠄⣿⣿⣿⣿⣿⠋⠄⣼⣆⢧⠹⣿⣆⠄⠈⠛⣄⠄⢬⣒⠙⠂⠈⢿⣿⣿⡄⠄⠈⢿⣿⡀⠄⠙⣿⠘⣿⣿⣿⣿",
    "⣿⣿⣿⣿⣿⣿⣿⣿⡇⠄⣿⣿⣿⣿⠏⢀⣼⣿⣿⣎⠁⠐⢿⠆⠄⠄⠈⠢⠄⠙⢷⣤⡀⠄⠙⠿⠷⠄⠄⠄⠹⠇⠄⠄⠘⠄⢸⣿⣿⣿",
    "⣿⣿⣿⣿⣿⣿⣿⣿⠄⠄⢻⣿⣿⠏⢀⣾⣿⣿⣿⣿⡦⠄⠄⡘⢆⠄⠄⠄⠄⠄⠄⠙⠻⡄⠄⠄⠉⡆⠄⠄⠄⠑⠄⢠⡀⠄⠄⣿⡿⣿",
    "⣿⣿⣿⣿⣿⣿⣿⣿⠄⠄⢸⣿⠋⣰⣿⣿⡿⢟⣫⣵⣾⣷⡄⢻⣄⠁⠄⠄⠠⣄⠄⠄⠄⠈⠂⠄⠄⠈⠄⠱⠄⠄⠄⠄⢷⢀⣠⣽⡇⣿",
    "⣿⣿⣿⣿⣿⣿⣿⣿⡄⠄⠄⢁⣚⣫⣭⣶⣾⣿⣿⣿⣿⣿⣿⣦⣽⣷⣄⠄⠄⠘⢷⣄⠄⠄⠄⠄⣠⠄⠄⠄⠄⠈⠉⠈⠻⢸⣿⣿⡇⣿",
    "⣿⣿⣿⣿⣿⣿⣿⣿⡇⠄⢠⣾⣿⣿⣿⣿⣿⡿⠿⠿⠟⠛⠿⣿⣿⣿⣿⣷⣤⣤⣤⣿⣷⣶⡶⠋⢀⡠⡐⢒⢶⣝⢿⡟⣿⢸⣿⣿⡃⣿",
    "⣿⣿⣿⢹⣿⢿⣿⣿⣷⢠⣿⣿⣿⣿⣯⠷⠐⠋⠋⠛⠉⠁⠛⠛⢹⣿⣿⣿⣿⣿⣿⣿⣿⣿⣷⡀⡏⠊⡼⢷⢱⣿⡾⡷⣿⢸⡏⣿⢰⣿",
    "⣿⣿⣿⢸⣿⡘⡿⣿⣿⠎⣿⠟⠋⢁⡀⡠⣒⡤⠬⢭⣖⢝⢷⣶⣬⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣷⢃⢔⠭⢵⣣⣿⠓⢵⣿⢸⢃⡇⢸⣿",
    "⣿⣿⣿⡄⣿⡇⠄⡘⣿⣷⡸⣴⣾⣿⢸⢱⢫⡞⣭⢻⡼⡏⣧⢿⣿⣿⣿⣿⣿⣿⣿⡿⣿⢿⡿⣿⣧⣕⣋⣉⣫⣵⣾⣿⡏⢸⠸⠁⢸⡏",
    "⣿⣿⣿⡇⠸⣷⠄⠈⠘⢿⣧⠹⣹⣿⣸⡼⣜⢷⣕⣪⡼⣣⡟⣾⣿⣿⢯⡻⣟⢯⡻⣿⣮⣷⣝⢮⣻⣿⢿⣿⣝⣿⣿⢿⣿⢀⠁⠄⢸⠄",
    "⣿⣿⡿⣇⠄⠹⡆⠄⠄⠈⠻⣧⠩⣊⣷⠝⠮⠕⠚⠓⠚⣩⣤⣝⢿⣿⣯⡿⣮⣷⣿⣾⣿⢻⣿⣿⣿⣾⣷⣽⣿⣿⣿⣿⡟⠄⠄⠄⠄⢸",
    "⠹⣿⡇⢹⠄⠄⠐⠄⠄⠄⠄⠈⠣⠉⡻⣟⢿⣝⢿⣝⠿⡿⣷⣝⣷⣝⣿⣿⣿⣿⣿⣿⣿⣧⢹⣿⣿⣿⣿⣿⣿⣿⣿⡟⣠⠄⠄⠄⠄⠈",
    "⠄⠘⠇⠄⠄⠄⠄⠄⠄⠄⠄⠄⠠⣌⠈⢳⢝⣮⣻⣿⣿⣮⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣾⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⠄⠄⠄⠄⢀",
    "⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⢻⣷⣤⣝⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⠇⠄⠄⠄⠄⣼",
    "⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⢻⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⠿⢿⣿⣿⣿⣿⣿⣿⣿⠏⠄⠄⠄⠄⣰⢩",
    "⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⢻⣿⣻⣿⣿⣿⣿⣿⣿⣿⣿⣿⠛⠋⠉⠉⠉⠄⠄⠄⠄⣸⣿⣿⣿⣿⡿⠃⠄⠄⠄⠄⣰⣿⣧",
    "⣷⡀⠄⠈⢦⡀⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⢻⣯⣿⣿⣿⣿⣿⣿⣿⣿⣷⣤⣤⣤⣶⣶⣶⣶⣾⣿⣿⣿⣿⡿⠋⠄⠄⠄⠄⠄⣰⣿⣿⣿",
    "⣿⣿⣦⡱⣌⢻⣦⡀⠄⠄⠄⠄⠄⠄⠄⠄⠄⠙⠿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⡿⠋⠄⠄⠄⠄⠄⠄⢰⣿⣿⣿⣿",
    "⣿⣿⣿⣿⣿⣷⣿⣿⣦⣐⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠉⠛⠻⢿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⡿⣫⡔⢀⣴⠄⠄⠄⡼⣠⣿⣿⣿⣿⣿",
    "⣿⣿⣿⣿⣿⣿⣿⣿⣿⠏⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠉⠉⠉⠙⠛⢛⣛⣛⣭⣾⣿⣴⣿⢇⣤⣦⣾⣿⣿⣿⣿⣿⣿⣿",
    "⣿⣿⣿⣿⣿⣿⣿⠟⠁⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠄⠈⠛⢿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿⣿",
];

#[derive(Clone, Copy)]
pub enum IntroStage {
    Portrait,
    /// Staged menu appearance (0.0..=1.0).
    AssembleMenu(f64),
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

    pub fn stage(&self) -> IntroStage {
        if !self.enabled {
            return IntroStage::Done;
        }
        let e = self.elapsed();
        if e < PORTRAIT_END {
            IntroStage::Portrait
        } else if e < TOTAL_SECS {
            let norm = ((e - PORTRAIT_END) / MENU_ASSEMBLE_SECS).clamp(0.0, 1.0);
            IntroStage::AssembleMenu(norm)
        } else {
            IntroStage::Done
        }
    }

    pub fn skip(&mut self) {
        self.enabled = false;
    }

    pub fn elapsed(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}

pub fn render_portrait(frame: &mut Frame, intro: &IntroState, status_note: &str) {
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

    // Smooth ease-in fade at start (0.35s) and smooth ease-out fade at end (1.6s)
    let fade_in = smoothstep((elapsed / 0.35).clamp(0.0, 1.0));
    let fade_out = if elapsed <= REVEAL_SECS + HOLD_SECS {
        1.0
    } else {
        1.0 - smoothstep((elapsed - (REVEAL_SECS + HOLD_SECS)) / FADE_OUT_SECS)
    };
    let alpha = fade_in * fade_out;

    draw_corner_marks(buf, area, lerp_rgb(BG_RGB, CHROME_RGB, alpha));

    let art_h = ART.len() as u16;
    let art_w = ART[0].chars().count() as u16;
    let start_x = area.x + area.width.saturating_sub(art_w) / 2;
    let footer_h = if area.height >= art_h + 4 { 3 } else { 0 };
    let start_y = area.y + area.height.saturating_sub(art_h + footer_h) / 2;

    let reveal = smoothstep((elapsed / REVEAL_SECS).clamp(0.0, 1.0));
    let exact_row = reveal * art_h as f64;
    let visible_rows = exact_row.ceil() as usize;

    for (row_idx, line) in ART.iter().enumerate() {
        if row_idx >= visible_rows {
            break;
        }
        let y = start_y + row_idx as u16;
        if y >= area.y + area.height {
            break;
        }

        // Soft per-row intensity so the scanline sweeps smoothly rather than popping
        let row_age = (exact_row - row_idx as f64).clamp(0.0, 1.0);
        let base_rgb = if reveal < 0.999 && row_idx + 1 == visible_rows {
            ACCENT_RGB
        } else if reveal < 0.999 && row_idx + 2 == visible_rows {
            (244, 212, 188)
        } else {
            ART_RGB
        };
        let row_color = lerp_rgb(BG_RGB, base_rgb, alpha * row_age);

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
        let status_txt = format!("CI-LINK // {}", status_note);
        let txt_x = area.x + area.width.saturating_sub(status_txt.chars().count() as u16) / 2;
        write_str(
            buf,
            txt_x,
            label_y,
            &status_txt,
            lerp_rgb(BG_RGB, DIM_RGB, alpha),
            area,
        );

        let bar_w = art_w.min(area.width.saturating_sub(4)) as usize;
        let bar_x = area.x + area.width.saturating_sub(bar_w as u16) / 2;
        let load_frac = smoothstep((elapsed / (REVEAL_SECS + HOLD_SECS)).clamp(0.0, 1.0));
        let filled = (load_frac * bar_w as f64).round() as usize;
        for i in 0..bar_w {
            let (sym, rgb) = if i < filled {
                ("─", if i + 4 >= filled { ACCENT_RGB } else { CHROME_RGB })
            } else {
                ("─", RULE_RGB)
            };
            if let Some(cell) = buf.cell_mut((bar_x + i as u16, label_y + 1)) {
                cell.set_symbol(sym)
                    .set_style(Style::default().fg(lerp_rgb(BG_RGB, rgb, alpha)).bg(BG));
            }
        }
    }
}

fn smoothstep(t: f64) -> f64 {
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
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
