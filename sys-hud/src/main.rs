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
use telemetry::{SortMode, SysState};

fn main() -> io::Result<()> {
	hud_updater::auto_update_if_needed(&hud_updater::UpdateConfig {
        binary_name: "sys-hud",
        current_version: env!("CARGO_PKG_VERSION"),
        default_repo: "fox-relay/gh-hud",
        accent: ratatui::style::Color::Rgb(56, 244, 232),
        bg: ratatui::style::Color::Rgb(4, 10, 13),
        interactive: false,
    });
    
    let mut sys = SysState::new();
    let intro_enabled = env::var("SYSHUD_NO_INTRO").map(|v| v != "1").unwrap_or(true);
    let mut intro_state = IntroState::new(intro_enabled);
    if !intro_enabled {
        sys.activate_graphs();
    }

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut sys, &mut intro_state);
    ratatui::restore();
    result
}

fn run(
    terminal: &mut DefaultTerminal,
    sys: &mut SysState,
    intro_state: &mut IntroState,
) -> io::Result<()> {
    let fps: u64 = env::var("SYSHUD_FPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);

    let idle_frame = if fps == 0 {
        Duration::from_millis(1000)
    } else {
        Duration::from_millis((1000 / fps.clamp(1, 30)).max(33))
    };
    let fast_poll = Duration::from_millis(1500);
    let proc_poll = Duration::from_millis(2500);

    let mut paused = fps == 0;
    let mut anim_t = 0.0_f64;
    let mut last_frame = Instant::now();
    let mut last_fast = Instant::now();
    let mut last_proc = Instant::now();

    loop {
        let now = Instant::now();
        let dt = now.duration_since(last_frame).as_secs_f64();
        last_frame = now;

        let phase = intro_state.phase();
        let animating = !matches!(phase, IntroPhase::Done);

        if !paused && !matches!(phase, IntroPhase::Portrait) {
            anim_t += dt;
        }
        if matches!(phase, IntroPhase::Done) {
            sys.activate_graphs();
        }

        terminal.draw(|frame| match phase {
            IntroPhase::Portrait => intro::render_portrait(frame, intro_state, &sys.host.hostname),
            IntroPhase::Assemble(stage) => ui::render(frame, sys, anim_t, Some(stage)),
            IntroPhase::Done => ui::render(frame, sys, anim_t, None),
        })?;

        let wait = if animating {
            Duration::from_millis(33)
        } else {
            idle_frame
        };

        // Read-only ttyd safe (ignores stdin errors/EOF)
        match event::poll(wait) {
            Ok(true) => {
                if let Ok(Event::Key(key)) = event::read() {
                    if key.kind == KeyEventKind::Press {
                        match key.code {
                            KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                                return Ok(());
                            }
                            KeyCode::Char('m') => {
                                sys.sort_mode = SortMode::Mem;
                                sys.sort_procs();
                            }
                            KeyCode::Char('c') => {
                                sys.sort_mode = SortMode::Cpu;
                                sys.sort_procs();
                            }
                            KeyCode::Char('p') => paused = !paused,
                            KeyCode::Enter | KeyCode::Char(' ') if animating => {
                                intro_state.skip();
                                sys.activate_graphs();
                            }
                            _ => {}
                        }
                    }
                }
            }
            Ok(false) => {}
            Err(_) => thread::sleep(wait),
        }

        if last_fast.elapsed() >= fast_poll {
            sys.poll_fast();
            last_fast = Instant::now();
        }
        if last_proc.elapsed() >= proc_poll {
            sys.poll_procs();
            last_proc = Instant::now();
        }
    }
}
