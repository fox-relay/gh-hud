use std::env;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Peer {
    pub name: String,
    pub ip: String,
    pub link: String,
    pub stage: Option<String>,
    pub run_id: Option<String>,
    pub tagged: bool,
}

#[derive(Clone)]
pub struct MeshSnapshot {
    pub peers: Vec<Peer>,
    pub error: Option<String>,
    pub updated_at: Instant,
}

pub struct TailscaleWatcher {
    state: Arc<Mutex<MeshSnapshot>>,
    force: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl TailscaleWatcher {
    pub fn spawn(host_filter: Option<String>) -> Self {
        let initial = fetch_once(host_filter.as_deref());
        let state = Arc::new(Mutex::new(initial));
        let force = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));

        let st_bg = Arc::clone(&state);
        let force_bg = Arc::clone(&force);
        let stop_bg = Arc::clone(&stop);

        thread::spawn(move || {
            let mut last = Instant::now();
            while !stop_bg.load(Ordering::Relaxed) {
                let forced = force_bg.swap(false, Ordering::Relaxed);
                if forced || last.elapsed() >= Duration::from_millis(2500) {
                    let snap = fetch_once(host_filter.as_deref());
                    if let Ok(mut guard) = st_bg.lock() {
                        *guard = snap;
                    }
                    last = Instant::now();
                }
                thread::sleep(Duration::from_millis(150));
            }
        });

        Self { state, force, stop }
    }

    pub fn snapshot(&self) -> MeshSnapshot {
        self.state
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| MeshSnapshot {
                peers: Vec::new(),
                error: Some("state lock error".into()),
                updated_at: Instant::now(),
            })
    }

    pub fn trigger_refresh(&self) {
        self.force.store(true, Ordering::Relaxed);
    }
}

impl Drop for TailscaleWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn env_host_filter() -> Option<String> {
    env::var("CI_MATCH")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

pub fn fetch_once(host_filter: Option<&str>) -> MeshSnapshot {
    match query_peers(host_filter) {
        Ok(peers) => MeshSnapshot {
            peers,
            error: None,
            updated_at: Instant::now(),
        },
        Err(e) => MeshSnapshot {
            peers: Vec::new(),
            error: Some(e),
            updated_at: Instant::now(),
        },
    }
}

fn query_peers(host_filter: Option<&str>) -> Result<Vec<Peer>, String> {
    let out = Command::new("tailscale")
        .args(["status", "--json"])
        .output()
        .map_err(|e| format!("tailscale exec error: {e}"))?;

    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if msg.is_empty() {
            "tailscale status failed".into()
        } else {
            msg
        });
    }

    let root: Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("tailscale JSON error: {e}"))?;
    let Some(peers_obj) = root.get("Peer").and_then(|v| v.as_object()) else {
        return Ok(Vec::new());
    };

    let mut peers = Vec::new();
    for peer in peers_obj.values() {
        let online = peer.get("Online").and_then(|v| v.as_bool()).unwrap_or(false);
        if !online {
            continue;
        }
        let os = peer
            .get("OS")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if os != "linux" {
            continue;
        }

        let name = peer
            .get("HostName")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        let dns = peer
            .get("DNSName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        if let Some(f) = host_filter {
            if !name.to_ascii_lowercase().contains(f) && !dns.contains(f) {
                continue;
            }
        }

        let ip = peer
            .get("TailscaleIPs")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .find(|s| !s.contains(':'))
            });

        let Some(ipv4) = ip else {
            continue;
        };

        let tagged = peer
            .get("Tags")
            .and_then(|v| v.as_array())
            .map(|a| !a.is_empty())
            .unwrap_or(false);

        let cur_addr = peer
            .get("CurAddr")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let relay = peer
            .get("Relay")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let link = if !cur_addr.is_empty() {
            "DIRECT".into()
        } else if !relay.is_empty() {
            format!("RELAY {}", relay.to_ascii_uppercase())
        } else {
            "MESH".into()
        };

        let (run_id, stage) = parse_blossom_host(&name);

        peers.push(Peer {
            name,
            ip: ipv4.to_string(),
            link,
            stage,
            run_id,
            tagged,
        });
    }

    // Prioritize tagged CI / blossom-* runners over any other Linux nodes
    peers.sort_by(|a, b| {
        let rank = |p: &Peer| -> u8 {
            let n = p.name.to_ascii_lowercase();
            if n.starts_with("blossom-") || p.tagged {
                0
            } else if n.contains("runner") || n.starts_with("ip-10-") || n.contains("ci") {
                1
            } else {
                2
            }
        };
        rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(&b.name))
    });

    Ok(peers)
}

/// Parses `blossom-50526973005-s2` -> `(Some("50526973005"), Some("STAGE 2"))`.
fn parse_blossom_host(name: &str) -> (Option<String>, Option<String>) {
    let parts: Vec<&str> = name.split('-').collect();
    let mut stage = None;
    let mut run_id = None;

    if let Some(last) = parts.last() {
        if let Some(num) = last
            .strip_prefix('s')
            .or_else(|| last.strip_prefix('S'))
        {
            if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
                stage = Some(format!("STAGE {num}"));
            }
        }
    }
    for part in &parts {
        if part.len() >= 6 && part.chars().all(|c| c.is_ascii_digit()) {
            run_id = Some((*part).to_string());
            break;
        }
    }

    (run_id, stage)
}
