mod intro;
mod telemetry;
mod ui;

use std::env;
use std::io;
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::DefaultTerminal;

use intro::{IntroPhase, IntroState};
use telemetry::{AppState, Config};

fn main() -> io::Result<()> {
	hud_updater::auto_update_if_needed(&hud_updater::UpdateConfig {
        binary_name: "rom-hud",
        current_version: env!("CARGO_PKG_VERSION"),
        default_repo: "fox-relay/gh-hud",
        accent: ratatui::style::Color::Rgb(232, 122, 62),
        bg: ratatui::style::Color::Rgb(10, 11, 13),
        interactive: false,
    });       
    let cfg = Config::from_env();
    let mut app = AppState::new(cfg);
    let intro_enabled = env::var("HUD_NO_INTRO").map(|v| v != "1").unwrap_or(true);
    let mut intro_state = IntroState::new(intro_enabled);
    if !intro_enabled {
        app.activate_graph();
    }

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app, &mut intro_state);
    ratatui::restore();
    result
}

fn ease_out_cubic(t: f64) -> f64 {
    let x = 1.0 - t.clamp(0.0, 1.0);
    1.0 - x * x * x
}

fn run(
    terminal: &mut DefaultTerminal,
    app: &mut AppState,
    intro_state: &mut IntroState,
) -> io::Result<()> {
    let hud_tick = Duration::from_millis(app.cfg.refresh_ms);
    let anim_frame = Duration::from_millis(33); // ~30 FPS during intro, block placement & bar sweep
    let mut last_telemetry = Instant::now();

    loop {
        let phase = intro_state.phase();
        let animating = !matches!(phase, IntroPhase::Done);

        // Activate the CPU graph at the very end, after blocks place and the bar finishes sweeping up
        if matches!(phase, IntroPhase::Done) {
            app.activate_graph();
        }

        terminal.draw(|frame| match phase {
            IntroPhase::Portrait => intro::render_portrait(frame, intro_state, &app.target),
            IntroPhase::Assemble(stage) => ui::render(frame, app, Some(stage), 0.0),
            IntroPhase::SpinUp(t) => ui::render(frame, app, None, ease_out_cubic(t)),
            IntroPhase::Done => ui::render(frame, app, None, 1.0),
        })?;

        let wait = if animating {
            anim_frame
        } else {
            hud_tick.saturating_sub(last_telemetry.elapsed())
        };

        // Never exit on stdin errors (read-only ttyd / non-interactive fd)
        match event::poll(wait) {
            Ok(true) => {
                if let Ok(Event::Key(key)) = event::read() {
                    if key.kind == KeyEventKind::Press {
                        match key.code {
                            KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                                return Ok(());
                            }
                            KeyCode::Enter | KeyCode::Char(' ') if animating => {
                                intro_state.skip();
                                app.activate_graph();
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(false) => {}
            Err(_) => thread::sleep(wait),
        }

        if last_telemetry.elapsed() >= hud_tick {
            app.tick();
            last_telemetry = Instant::now();
        }
    }
}
