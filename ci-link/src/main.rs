mod intro;
mod tailscale;
mod ui;

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use hud_updater::{auto_update_if_needed, manual_update, UpdateConfig};
use ratatui::style::Color;
use ratatui::DefaultTerminal;

use intro::{IntroStage, IntroState};
use tailscale::{env_host_filter, fetch_once, Peer, TailscaleWatcher};
use ui::LaunchTarget;

const DEFAULT_REPO: &str = "fox-relay/gh-hud";
const HANDOFF_FADE_SECS: f64 = 0.45;
const RECONNECT_BACKOFF_SECS: f64 = 3.0;

const CMD_ROM_HUD: &str = "TERM=xterm-256color LANG=C.UTF-8 exec /usr/local/bin/hud";
const CMD_SYS_HUD: &str = "TERM=xterm-256color LANG=C.UTF-8 sh -c 'if [ -x /usr/local/bin/sys-hud ]; then exec /usr/local/bin/sys-hud; elif [ -x /usr/local/libexec/sys-hud ]; then exec /usr/local/libexec/sys-hud; elif [ -x /tmp/glances-venv/bin/glances ]; then exec /tmp/glances-venv/bin/glances; else exec top; fi'";

#[derive(Clone)]
struct SshConfig {
    user: String,
    key_path: PathBuf,
}

impl SshConfig {
    fn from_env() -> Self {
        let home = env::var("HOME").unwrap_or_else(|_| ".".into());
        let key_path = env::var("CI_KEY")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(&home).join(".ssh/miku-blossom-ci"));
        let user = env::var("CI_USER").unwrap_or_else(|_| "ci-debug".into());
        Self { user, key_path }
    }
}

enum AppPhase {
    Intro,
    Menu,
    Connecting {
        target: LaunchTarget,
        peer: Peer,
        started: Instant,
        rx: Receiver<Result<PathBuf, String>>,
        ready_sock: Option<PathBuf>,
        fade_started: Option<Instant>,
    },
    Waiting {
        target: LaunchTarget,
        started: Instant,
        earliest_retry: Instant,
        reason: String,
    },
}

fn updater_cfg() -> UpdateConfig<'static> {
    UpdateConfig {
        binary_name: "ci",
        current_version: env!("CARGO_PKG_VERSION"),
        default_repo: DEFAULT_REPO,
        accent: Color::Rgb(232, 122, 62),
        bg: Color::Rgb(10, 11, 13),
        interactive: true,
    }
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let host_filter = env_host_filter();

    if let Some(cmd) = args.first().map(|s| s.as_str()) {
        match cmd {
            "-h" | "--help" | "help" => {
                println!(
                    "ci v{} // Tailscale runner launcher ({DEFAULT_REPO})\n\n\
                     Usage:\n  \
                       ci          Animated intro + centered terminal launcher\n  \
                       ci hud      Direct connect to rom-hud\n  \
                       ci sys      Direct connect to sys-hud (or glances fallback)\n  \
                       ci sh       Direct SSH shell on active runner\n  \
                       ci ip       Print active runner Tailscale IP\n  \
                       ci update   Check & install latest release\n\n\
                     Env overrides: CI_KEY, CI_USER, CI_MATCH, HUD_REPO, HUD_NO_UPDATE=1, CI_NO_INTRO=1",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            "update" | "upgrade" => {
                if let Err(e) = manual_update(&updater_cfg()) {
                    eprintln!("Update failed: {e}");
                    std::process::exit(1);
                }
                return Ok(());
            }
            "ip" => {
                let snap = fetch_once(host_filter.as_deref());
                if let Some(peer) = snap.peers.first() {
                    println!("{}", peer.ip);
                    return Ok(());
                }
                eprintln!("No online Linux runner found on Tailscale.");
                std::process::exit(1);
            }
            _ => {}
        }
    }

    let direct_target = match args.first().map(|s| s.as_str()) {
        Some("hud" | "rom") => Some(LaunchTarget::RomHud),
        Some("sys" | "mon") => Some(LaunchTarget::SysHud),
        Some("sh" | "ssh" | "shell") => Some(LaunchTarget::Shell),
        Some(other) => {
            eprintln!("Unknown command: {other} (try `ci --help`)");
            std::process::exit(2);
        }
        None => None,
    };

    // Automatic release check before booting the launcher UI
    auto_update_if_needed(&updater_cfg());

    let ssh_cfg = SshConfig::from_env();
    let watcher = TailscaleWatcher::spawn(host_filter);

    let intro_enabled = direct_target.is_none()
        && env::var("CI_NO_INTRO").map(|v| v != "1").unwrap_or(true);
    let mut intro = IntroState::new(intro_enabled);

    let mut phase = match direct_target {
        Some(target) => {
            let snap = watcher.snapshot();
            if let Some(peer) = snap.peers.first().cloned() {
                start_connecting(&ssh_cfg, target, peer)
            } else {
                AppPhase::Waiting {
                    target,
                    started: Instant::now(),
                    earliest_retry: Instant::now(),
                    reason: "Waiting for online blossom-* runner on Tailscale...".into(),
                }
            }
        }
        None if intro_enabled => AppPhase::Intro,
        None => AppPhase::Menu,
    };

    let mut selected = 0usize;
    let mut peer_idx = 0usize;
    let mut notice: Option<(String, Instant)> = None;
    let mut tick = 0usize;

    let mut terminal = ratatui::init();
    let res = run_loop(
        &mut terminal,
        &ssh_cfg,
        &watcher,
        &mut intro,
        &mut phase,
        &mut selected,
        &mut peer_idx,
        &mut notice,
        &mut tick,
    );
    ratatui::restore();
    res
}

#[allow(clippy::too_many_arguments)]
fn run_loop(
    terminal: &mut DefaultTerminal,
    ssh_cfg: &SshConfig,
    watcher: &TailscaleWatcher,
    intro: &mut IntroState,
    phase: &mut AppPhase,
    selected: &mut usize,
    peer_idx: &mut usize,
    notice: &mut Option<(String, Instant)>,
    tick: &mut usize,
) -> io::Result<()> {
    let frame_step = Duration::from_millis(33);

    loop {
        *tick = tick.wrapping_add(1);
        let snap = watcher.snapshot();
        if !snap.peers.is_empty() && *peer_idx >= snap.peers.len() {
            *peer_idx = 0;
        }
        if notice
            .as_ref()
            .map(|(_, t)| t.elapsed() >= Duration::from_secs(4))
            .unwrap_or(false)
        {
            *notice = None;
        }

        // Advance async phase transitions
        let mut launch_now: Option<(LaunchTarget, Peer, PathBuf)> = None;
        let mut fail_to_wait: Option<(LaunchTarget, String)> = None;

        match phase {
            AppPhase::Intro => {
                if matches!(intro.stage(), IntroStage::Done) {
                    *phase = AppPhase::Menu;
                }
            }
            AppPhase::Connecting {
                target,
                peer,
                rx,
                ready_sock,
                fade_started,
                ..
            } => {
                if ready_sock.is_none() {
                    match rx.try_recv() {
                        Ok(Ok(sock)) => {
                            *ready_sock = Some(sock);
                            *fade_started = Some(Instant::now());
                        }
                        Ok(Err(err)) => {
                            fail_to_wait = Some((*target, err));
                        }
                        Err(TryRecvError::Disconnected) => {
                            fail_to_wait = Some((*target, "SSH handshake interrupted".into()));
                        }
                        Err(TryRecvError::Empty) => {}
                    }
                } else if let (Some(sock), Some(fs)) = (ready_sock.as_ref(), fade_started.as_ref()) {
                    if fs.elapsed().as_secs_f64() >= HANDOFF_FADE_SECS {
                        launch_now = Some((*target, peer.clone(), sock.clone()));
                    }
                }
            }
            AppPhase::Waiting {
                target,
                earliest_retry,
                ..
            } => {
                if Instant::now() >= *earliest_retry {
                    if let Some(peer) = snap.peers.get(*peer_idx).or_else(|| snap.peers.first()) {
                        *phase = start_connecting(ssh_cfg, *target, peer.clone());
                    }
                }
            }
            AppPhase::Menu => {}
        }

        if let Some((target, reason)) = fail_to_wait {
            let now = Instant::now();
            *phase = AppPhase::Waiting {
                target,
                started: now,
                earliest_retry: now + Duration::from_secs_f64(RECONNECT_BACKOFF_SECS),
                reason,
            };
            continue;
        }

        // Hand off TTY over the already-authenticated ControlMaster socket
        if let Some((target, peer, sock)) = launch_now {
            ratatui::restore();
            let exit_ok = exec_ssh_mux(ssh_cfg, &peer, target, &sock);
            close_mux_socket(ssh_cfg, &peer, &sock);
            *terminal = ratatui::init();
            drain_input();
            watcher.trigger_refresh();

            match exit_ok {
                Ok(true) => {
                    *phase = AppPhase::Menu;
                }
                Ok(false) => {
                    let now = Instant::now();
                    *phase = AppPhase::Waiting {
                        target,
                        started: now,
                        earliest_retry: now + Duration::from_secs_f64(RECONNECT_BACKOFF_SECS),
                        reason: "Link dropped (stage ended or runner rebooting). Auto-reconnecting..."
                            .into(),
                    };
                }
                Err(msg) => {
                    *notice = Some((msg, Instant::now()));
                    *phase = AppPhase::Menu;
                }
            }
            continue;
        }

        // Draw current frame
        let pulse = (*tick / 15) % 2 == 0;
        let notice_ref = notice.as_ref().map(|(s, _)| s.as_str());
        terminal.draw(|frame| match phase {
            AppPhase::Intro => match intro.stage() {
                IntroStage::Portrait => {
                    let note = snap
                        .peers
                        .first()
                        .map(|p| format!("NODE DETECTED · {} ({})", p.name, p.ip))
                        .unwrap_or_else(|| "SCANNING TAILSCALE MESH".into());
                    intro::render_portrait(frame, intro, &note);
                }
                IntroStage::AssembleMenu(p) => {
                    ui::render_menu(frame, &snap, *peer_idx, *selected, notice_ref, pulse, Some(p));
                }
                IntroStage::Done => {
                    ui::render_menu(frame, &snap, *peer_idx, *selected, notice_ref, pulse, None);
                }
            },
            AppPhase::Menu => {
                ui::render_menu(frame, &snap, *peer_idx, *selected, notice_ref, pulse, None);
            }
            AppPhase::Connecting {
                target,
                peer,
                started,
                fade_started,
                ..
            } => {
                let fade = fade_started
                    .map(|fs| (fs.elapsed().as_secs_f64() / HANDOFF_FADE_SECS).clamp(0.0, 1.0));
                ui::render_connecting(frame, *target, peer, started.elapsed().as_secs_f64(), *tick, fade);
            }
            AppPhase::Waiting {
                target,
                started,
                reason,
                ..
            } => {
                ui::render_waiting(frame, *target, started.elapsed().as_secs_f64(), *tick, reason);
            }
        })?;

        // Handle keyboard input
        if event::poll(frame_step)? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }
                if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
                    return Ok(());
                }

                match phase {
                    AppPhase::Intro => match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                        KeyCode::Enter | KeyCode::Char(' ') => {
                            intro.skip();
                            *phase = AppPhase::Menu;
                        }
                        _ => {}
                    },
                    AppPhase::Menu => match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                        KeyCode::Up | KeyCode::Char('k') => {
                            *selected = (*selected + LaunchTarget::ALL.len() - 1)
                                % LaunchTarget::ALL.len();
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            *selected = (*selected + 1) % LaunchTarget::ALL.len();
                        }
                        KeyCode::Left if snap.peers.len() > 1 => {
                            *peer_idx = (*peer_idx + snap.peers.len() - 1) % snap.peers.len();
                        }
                        KeyCode::Right if snap.peers.len() > 1 => {
                            *peer_idx = (*peer_idx + 1) % snap.peers.len();
                        }
                        KeyCode::Char('r') => {
                            watcher.trigger_refresh();
                            let age = snap.updated_at.elapsed().as_secs();
                            *notice = Some((
                                format!("Rescanning Tailscale mesh (last sync {age}s ago)..."),
                                Instant::now(),
                            ));
                        }
                        KeyCode::Char('1') => {
                            *selected = 0;
                            begin_launch(ssh_cfg, &snap, *peer_idx, LaunchTarget::RomHud, phase, notice);
                        }
                        KeyCode::Char('2') => {
                            *selected = 1;
                            begin_launch(ssh_cfg, &snap, *peer_idx, LaunchTarget::SysHud, phase, notice);
                        }
                        KeyCode::Char('3') => {
                            *selected = 2;
                            begin_launch(ssh_cfg, &snap, *peer_idx, LaunchTarget::Shell, phase, notice);
                        }
                        KeyCode::Enter | KeyCode::Char(' ') => {
                            begin_launch(
                                ssh_cfg,
                                &snap,
                                *peer_idx,
                                LaunchTarget::ALL[*selected],
                                phase,
                                notice,
                            );
                        }
                        _ => {}
                    },
                    AppPhase::Connecting {
                        peer, ready_sock, ..
                    } => {
                        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
                            if let Some(sock) = ready_sock.take() {
                                close_mux_socket(ssh_cfg, peer, &sock);
                            }
                            if key.code == KeyCode::Char('q') {
                                return Ok(());
                            }
                            *phase = AppPhase::Menu;
                        }
                    }
                    AppPhase::Waiting { .. } => match key.code {
                        KeyCode::Char('q') => return Ok(()),
                        KeyCode::Esc => *phase = AppPhase::Menu,
                        _ => {}
                    },
                }
            }
        }
    }
}

fn begin_launch(
    ssh_cfg: &SshConfig,
    snap: &tailscale::MeshSnapshot,
    peer_idx: usize,
    target: LaunchTarget,
    phase: &mut AppPhase,
    notice: &mut Option<(String, Instant)>,
) {
    if !ssh_cfg.key_path.exists() {
        *notice = Some((
            format!("SSH key missing: {}", ssh_cfg.key_path.display()),
            Instant::now(),
        ));
        return;
    }

    if let Some(peer) = snap.peers.get(peer_idx).or_else(|| snap.peers.first()) {
        *phase = start_connecting(ssh_cfg, target, peer.clone());
    } else {
        let now = Instant::now();
        *phase = AppPhase::Waiting {
            target,
            started: now,
            earliest_retry: now,
            reason: "Waiting for online blossom-* runner on Tailscale...".into(),
        };
    }
}

fn start_connecting(ssh_cfg: &SshConfig, target: LaunchTarget, peer: Peer) -> AppPhase {
    let (tx, rx) = mpsc::channel();
    let cfg = ssh_cfg.clone();
    let peer_bg = peer.clone();
    let sock = PathBuf::from(format!("/tmp/ci-ssh-{}.sock", std::process::id()));

    thread::spawn(move || {
        let res = open_mux_socket(&cfg, &peer_bg, &sock);
        match res {
            Ok(path) => {
                if tx.send(Ok(path.clone())).is_err() {
                    close_mux_socket(&cfg, &peer_bg, &path);
                }
            }
            Err(e) => {
                let _ = tx.send(Err(e));
            }
        }
    });

    AppPhase::Connecting {
        target,
        peer,
        started: Instant::now(),
        rx,
        ready_sock: None,
        fade_started: None,
    }
}

fn open_mux_socket(ssh_cfg: &SshConfig, peer: &Peer, sock: &Path) -> Result<PathBuf, String> {
    let _ = fs::remove_file(sock);
    let status = Command::new("ssh")
        .arg("-i")
        .arg(&ssh_cfg.key_path)
        .args([
            "-o",
            "ControlMaster=yes",
            "-o",
            "ControlPersist=30",
            "-o",
            &format!("ControlPath={}", sock.display()),
            "-o",
            "BatchMode=yes",
            "-o",
            "StrictHostKeyChecking=no",
            "-o",
            "UserKnownHostsFile=/dev/null",
            "-o",
            "LogLevel=ERROR",
            "-o",
            "ConnectTimeout=8",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            &format!("{}@{}", ssh_cfg.user, peer.ip),
            "true",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("Failed to spawn ssh: {e}"))?;

    if status.success() && sock.exists() {
        Ok(sock.to_path_buf())
    } else {
        let _ = fs::remove_file(sock);
        Err("SSH handshake timed out or runner sshd is still booting. Retrying...".into())
    }
}

fn exec_ssh_mux(
    ssh_cfg: &SshConfig,
    peer: &Peer,
    target: LaunchTarget,
    sock: &Path,
) -> Result<bool, String> {
    let mut cmd = Command::new("ssh");
    cmd.arg("-i").arg(&ssh_cfg.key_path).args([
        "-S",
        &sock.to_string_lossy(),
        "-o",
        "ControlMaster=auto",
        "-o",
        "StrictHostKeyChecking=no",
        "-o",
        "UserKnownHostsFile=/dev/null",
        "-o",
        "LogLevel=ERROR",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
    ]);

    match target {
        LaunchTarget::RomHud => {
            cmd.arg("-t")
                .arg(format!("{}@{}", ssh_cfg.user, peer.ip))
                .arg(CMD_ROM_HUD);
        }
        LaunchTarget::SysHud => {
            cmd.arg("-t")
                .arg(format!("{}@{}", ssh_cfg.user, peer.ip))
                .arg(CMD_SYS_HUD);
        }
        LaunchTarget::Shell => {
            cmd.arg(format!("{}@{}", ssh_cfg.user, peer.ip));
        }
    }

    cmd.status()
        .map(|s| s.success())
        .map_err(|e| format!("Failed to attach ssh session: {e}"))
}

fn close_mux_socket(ssh_cfg: &SshConfig, peer: &Peer, sock: &Path) {
    if sock.exists() {
        let _ = Command::new("ssh")
            .args([
                "-S",
                &sock.to_string_lossy(),
                "-O",
                "exit",
                &format!("{}@{}", ssh_cfg.user, peer.ip),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = fs::remove_file(sock);
    }
}

fn drain_input() {
    while event::poll(Duration::ZERO).unwrap_or(false) {
        let _ = event::read();
    }
}
