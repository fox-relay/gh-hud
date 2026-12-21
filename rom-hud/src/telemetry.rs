use std::collections::{HashMap, VecDeque};
use std::env;
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const CPU_HISTORY_CAP: usize = 64;
const LOG_STREAM_CAP: usize = 24;
const INITIAL_LOG_TAIL_BYTES: u64 = 262_144;
const RATE_WINDOW_SECS: u64 = 60;
const SOONG_ANALYSIS_MAX_TOTAL: u64 = 2000;

#[derive(Clone)]
pub struct Config {
    pub rom_root: PathBuf,
    pub out_dir: PathBuf,
    pub status_file: PathBuf,
    pub build_log: PathBuf,
    pub mem_log: PathBuf,
    pub progress_pid_file: PathBuf,
    pub prev_total_file: Option<PathBuf>,
    pub refresh_ms: u64,
}

impl Config {
    pub fn from_env() -> Self {
        let rom_root =
            PathBuf::from(env::var("ROM_ROOT").unwrap_or_else(|_| "/home/runner/rom".into()));
        let out_dir = PathBuf::from(
            env::var("HUD_OUT")
                .or_else(|_| env::var("OUT"))
                .unwrap_or_else(|_| rom_root.join("src/out").to_string_lossy().into_owned()),
        );
        let status_file = PathBuf::from(
            env::var("HUD_STATUS_FILE")
                .unwrap_or_else(|_| rom_root.join("status").to_string_lossy().into_owned()),
        );
        let build_log = PathBuf::from(env::var("HUD_BUILD_LOG").unwrap_or_else(|_| {
            rom_root
                .join("diagnostics/build.log")
                .to_string_lossy()
                .into_owned()
        }));
        let mem_log = PathBuf::from(env::var("HUD_MEM_LOG").unwrap_or_else(|_| {
            rom_root
                .join("diagnostics/mem.log")
                .to_string_lossy()
                .into_owned()
        }));
        let progress_pid_file = rom_root.join("diagnostics/progress.pid");
        let prev_total_file = env::var("RUNNER_TEMP")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(|t| PathBuf::from(t).join("runtime-chain/prev_total"))
            .or_else(|| {
                env::var("HUD_PREV_TOTAL")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
                    .map(PathBuf::from)
            });

        let refresh_ms = env::var("HUD_REFRESH")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|s| (s.clamp(0.25, 5.0) * 1000.0) as u64)
            .unwrap_or(500);

        Self {
            rom_root,
            out_dir,
            status_file,
            build_log,
            mem_log,
            progress_pid_file,
            prev_total_file,
            refresh_ms,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BuildStatus {
    Waiting,
    Syncing,
    Unpacking,
    Initializing,
    Analyzing,
    Compiling,
    Packing,
    Uploading,
    Paused,
    Complete,
    Failed,
}

impl BuildStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "WAITING",
            Self::Syncing => "SYNCING",
            Self::Unpacking => "UNPACKING",
            Self::Initializing => "INITIALIZING",
            Self::Analyzing => "ANALYZING",
            Self::Compiling => "BUILDING",
            Self::Packing => "PACKING",
            Self::Uploading => "UPLOADING",
            Self::Paused => "PAUSED",
            Self::Complete => "COMPLETE",
            Self::Failed => "FAILED",
        }
    }

    pub fn is_working(self) -> bool {
        matches!(
            self,
            Self::Syncing
                | Self::Unpacking
                | Self::Initializing
                | Self::Analyzing
                | Self::Compiling
                | Self::Packing
                | Self::Uploading
        )
    }
}

#[derive(Clone, Default)]
pub struct MemStats {
    pub ram_used: u64,
    pub ram_total: u64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub cg_used: Option<u64>,
    pub cg_high: Option<u64>,
    pub psi_full: Option<f64>,
}

#[derive(Clone, Default)]
pub struct DiskStats {
    pub used: u64,
    pub total: u64,
    pub free: u64,
}

#[derive(Clone, Default)]
pub struct MemGuardInfo {
    pub psi_full: Option<f64>,
    pub top_proc: Option<String>,
    pub swap_used_mb: Option<u64>,
    pub swap_total_mb: Option<u64>,
    pub kill_alert: Option<String>,
}

#[derive(Clone, Copy)]
struct CpuSnapshot {
    total: u64,
    idle: u64,
}

struct LogTailer {
    inode: u64,
    offset: u64,
    partial: String,
    pub log_progress: Option<(u64, u64)>,
    pub errors: u64,
    pub warnings: u64,
    pub lines: VecDeque<String>,
    pub saw_siso: bool,
    pub was_reset: bool,
}

impl LogTailer {
    fn new() -> Self {
        Self {
            inode: 0,
            offset: 0,
            partial: String::new(),
            log_progress: None,
            errors: 0,
            warnings: 0,
            lines: VecDeque::with_capacity(LOG_STREAM_CAP + 2),
            saw_siso: false,
            was_reset: false,
        }
    }

    fn reset(&mut self) {
        self.inode = 0;
        self.offset = 0;
        self.partial.clear();
        self.errors = 0;
        self.warnings = 0;
        self.lines.clear();
        self.log_progress = None;
        self.saw_siso = false;
        self.was_reset = true;
    }

    fn poll(&mut self, path: &Path) {
        self.was_reset = false;
        let Ok(mut file) = File::open(path) else {
            if self.inode != 0 {
                self.reset();
            }
            return;
        };
        let Ok(meta) = file.metadata() else {
            return;
        };
        let len = meta.len();
        let ino = meta.ino();

        if (self.inode != 0 && ino != self.inode) || len < self.offset {
            self.reset();
        }
        self.inode = ino;

        let mut jumped_tail = false;
        if self.offset == 0 && len > INITIAL_LOG_TAIL_BYTES {
            self.offset = len - INITIAL_LOG_TAIL_BYTES;
            jumped_tail = true;
        }
        if len == self.offset {
            return;
        }

        let to_read = (len - self.offset).min(INITIAL_LOG_TAIL_BYTES as u64) as usize;
        if file.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut buf = vec![0u8; to_read];
        let Ok(n) = file.read(&mut buf) else {
            return;
        };
        if n == 0 {
            return;
        }

        self.offset += n as u64;
        self.partial.push_str(&String::from_utf8_lossy(&buf[..n]));

        let mut drop_first = jumped_tail;
        while let Some(nl) = self.partial.find('\n') {
            let raw_line: String = self.partial.drain(..=nl).collect();
            if drop_first {
                drop_first = false;
                continue;
            }
            self.ingest_line(&raw_line);
        }
    }

    fn ingest_line(&mut self, raw: &str) {
        let last_cr = raw.trim_end_matches('\n').rsplit('\r').next().unwrap_or("");
        let clean = strip_ansi(last_cr).trim().to_string();
        if clean.is_empty() {
            return;
        }

        let lower = clean.to_ascii_lowercase();
        if lower.contains("siso") {
            self.saw_siso = true;
        }

        if lower.contains("memory stall") {
            self.warnings += 1;
        } else if lower.contains("error:") || clean.starts_with("FAILED:") {
            self.errors += 1;
        } else if lower.contains("warning:") {
            self.warnings += 1;
        }

        if let Some((cur, tot)) = parse_any_bracket_progress(&clean) {
            self.log_progress = Some((tot, cur));
        }

        if self.lines.len() >= LOG_STREAM_CAP {
            self.lines.pop_front();
        }
        self.lines.push_back(clean);
    }
}

pub struct AppState {
    pub cfg: Config,
    pub tick_count: u64,
    pub host: String,
    pub target: String,
    pub device: String,
    pub platform: String,
    pub stage_label: String,
    pub status: BuildStatus,

    // Real compile progress (total > 2000)
    pub total: u64,
    pub current: u64,
    // Separate Soong analysis counters (total <= 2000)
    pub analysis_total: u64,
    pub analysis_current: u64,

    pub cpu_pct: f64,
    pub cpu_history: VecDeque<f64>,
    pub mem: MemStats,
    pub disk: DiskStats,
    pub mem_guard: MemGuardInfo,

    pub elapsed_secs: f64,
    pub prev_total_secs: Option<u64>,
    pub rate_per_min: Option<f64>,
    pub eta_secs: Option<u64>,

    pub log_lines: Vec<String>,
    pub errors: u64,
    pub warnings: u64,
    pub package_zip: Option<(String, u64)>,

    started_at: Instant,
    phase_started_at: Instant,
    last_phase: BuildStatus,
    last_cpu_snap: Option<CpuSnapshot>,
    graph_active: bool,
    has_cpu_sample: bool,
    last_meta_scan: Instant,
    last_memlog_scan: Instant,
    last_proc_phase_scan: Instant,
    inferred_proc_phase: Option<BuildStatus>,
    cached_android_ver: Option<String>,
    rate_samples: VecDeque<(Instant, u64)>,
    tailer: LogTailer,
}

impl AppState {
    pub fn new(cfg: Config) -> Self {
        let now = Instant::now();
        let past = now - Duration::from_secs(60);
        let init_device = env::var("DEVICE").unwrap_or_default();
        let stage_label = build_stage_label(&init_device);
        let mut s = Self {
            cfg,
            tick_count: 0,
            host: read_hostname(),
            target: "AOSP_BUILD".into(),
            device: init_device,
            platform: "AOSP".into(),
            stage_label,
            status: BuildStatus::Waiting,
            total: 0,
            current: 0,
            analysis_total: 0,
            analysis_current: 0,
            cpu_pct: 0.0,
            cpu_history: VecDeque::with_capacity(CPU_HISTORY_CAP + 1),
            mem: MemStats::default(),
            disk: DiskStats::default(),
            mem_guard: MemGuardInfo::default(),
            elapsed_secs: 0.0,
            prev_total_secs: None,
            rate_per_min: None,
            eta_secs: None,
            log_lines: Vec::new(),
            errors: 0,
            warnings: 0,
            package_zip: None,
            started_at: now,
            phase_started_at: now,
            last_phase: BuildStatus::Waiting,
            last_cpu_snap: read_cpu_snapshot(),
            graph_active: false,
            has_cpu_sample: false,
            last_meta_scan: past,
            last_memlog_scan: past,
            last_proc_phase_scan: past,
            inferred_proc_phase: None,
            cached_android_ver: env::var("ROM_VERSION").ok().filter(|v| !v.trim().is_empty()),
            rate_samples: VecDeque::new(),
            tailer: LogTailer::new(),
        };
        s.tick();
        s
    }

    pub fn activate_graph(&mut self) {
        if !self.graph_active {
            self.graph_active = true;
            self.cpu_history.clear();
            if self.has_cpu_sample {
                self.cpu_history.push_back(self.cpu_pct);
            }
        }
    }

    pub fn tick(&mut self) {
        let now = Instant::now();
        self.tick_count = self.tick_count.wrapping_add(1);

        // 1. CPU & Memory (host + blossombuild cgroup)
        if let Some(cur) = read_cpu_snapshot() {
            if let Some(prev) = self.last_cpu_snap {
                let dt = cur.total.saturating_sub(prev.total);
                let di = cur.idle.saturating_sub(prev.idle);
                if dt > 0 {
                    self.cpu_pct =
                        ((dt.saturating_sub(di)) as f64 * 100.0 / dt as f64).clamp(0.0, 100.0);
                    self.has_cpu_sample = true;
                    if self.graph_active {
                        if self.cpu_history.len() >= CPU_HISTORY_CAP {
                            self.cpu_history.pop_front();
                        }
                        self.cpu_history.push_back(self.cpu_pct);
                    }
                }
            }
            self.last_cpu_snap = Some(cur);
        }
        self.mem = read_memory();

        // 2. Tail diagnostics/build.log
        self.tailer.poll(&self.cfg.build_log);
        if self.tailer.was_reset {
            self.total = 0;
            self.current = 0;
            self.analysis_total = 0;
            self.analysis_current = 0;
            self.rate_samples.clear();
        }
        self.errors = self.tailer.errors;
        self.warnings = self.tailer.warnings;
        self.log_lines = self.tailer.lines.iter().cloned().collect();

        // 3. Tail diagnostics/mem.log every 2.5s
        if now.duration_since(self.last_memlog_scan) >= Duration::from_millis(2500) {
            self.mem_guard = read_mem_log(&self.cfg.mem_log);
            if self.mem.swap_total == 0 {
                if let (Some(u), Some(t)) =
                    (self.mem_guard.swap_used_mb, self.mem_guard.swap_total_mb)
                {
                    self.mem.swap_used = u * 1024 * 1024;
                    self.mem.swap_total = t * 1024 * 1024;
                }
            }
            self.last_memlog_scan = now;
        }

        // 4. Progress (.pb primary for A17 Siso, build.log fallback for A14-A16 Ninja)
        let pb_path = self.cfg.out_dir.join("build_progress.pb");
        let pb_exists = pb_path.exists();
        let pb_res = if pb_exists {
            read_progress_pb(&pb_path)
        } else {
            None
        };

        if let Some((tot, cur)) = pb_res {
            if tot > SOONG_ANALYSIS_MAX_TOTAL {
                self.total = tot;
                self.current = cur;
            } else if tot > 0 {
                self.analysis_total = tot;
                self.analysis_current = cur;
                self.total = 0;
                self.current = 0;
            }
        } else if !pb_exists {
            if let Some((tot, cur)) = self.tailer.log_progress {
                if tot > SOONG_ANALYSIS_MAX_TOTAL {
                    self.total = tot;
                    self.current = cur;
                } else if tot > 0 && self.total == 0 {
                    self.analysis_total = tot;
                    self.analysis_current = cur;
                }
            } else {
                self.total = 0;
                self.current = 0;
                self.analysis_total = 0;
                self.analysis_current = 0;
            }
        }
        // If pb_exists && pb_res.is_none(): transient mid-write read, preserve previous counters

        let has_compile = self.total > SOONG_ANALYSIS_MAX_TOTAL;
        let has_analysis = !has_compile && self.analysis_total > 0;

        // 5. Cheap metadata, workspace disk statvfs, package ZIP & prev_total every 5s
        if now.duration_since(self.last_meta_scan) >= Duration::from_secs(5) {
            let (target, device, detected_ver) =
                detect_build_meta(&self.cfg.rom_root, &self.cfg.out_dir);
            self.target = target;
            if !device.is_empty() {
                self.device = device;
            }
            if self.cached_android_ver.is_none() {
                self.cached_android_ver = detected_ver;
            }

            let backend = if self.tailer.saw_siso
                || self
                    .cached_android_ver
                    .as_deref()
                    .map(|v| v.starts_with("17"))
                    .unwrap_or(false)
            {
                "Siso"
            } else {
                "Ninja"
            };
            let flavor = env::var("BUILD_FLAVOR")
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());

            let mut parts = Vec::new();
            if let Some(v) = &self.cached_android_ver {
                parts.push(format!("Android {v}"));
            } else {
                parts.push("AOSP".into());
            }
            if let Some(f) = flavor {
                parts.push(f);
            }
            parts.push(backend.into());
            self.platform = parts.join(" · ");

            self.stage_label = build_stage_label(&self.device);
            self.disk = read_disk_stats(&self.cfg.rom_root);
            self.package_zip = find_latest_zip(&self.cfg.out_dir, &self.device);
            self.prev_total_secs = self
                .cfg
                .prev_total_file
                .as_deref()
                .and_then(|p| fs::read_to_string(p).ok())
                .and_then(|s| s.trim().parse::<f64>().ok())
                .map(|v| v.max(0.0) as u64);
            self.last_meta_scan = now;
        }

        // 6. Lightweight phase inference only when no active compile/analysis progress yet
        if !has_compile && !has_analysis && now.duration_since(self.last_proc_phase_scan) >= Duration::from_secs(3) {
            self.inferred_proc_phase = detect_proc_phase();
            self.last_proc_phase_scan = now;
        }

        // 7. Derive status (ignores stale status file if build.log or build_progress.pb is newer)
        let stage_status = read_fresh_status(&self.cfg.status_file, &self.cfg.build_log, &pb_path);
        self.status = match stage_status.as_deref() {
            Some("done") => BuildStatus::Complete,
            Some("failed") => BuildStatus::Failed,
            Some("timeout") => BuildStatus::Paused,
            _ if has_compile => BuildStatus::Compiling,
            _ if has_analysis => BuildStatus::Analyzing,
            _ if self.inferred_proc_phase.is_some() => self.inferred_proc_phase.unwrap(),
            _ => BuildStatus::Waiting,
        };

        // 8. Stage elapsed (prefers progress.pid mtime when attached late) & rolling 60s rate / ETA
        if self.status != self.last_phase {
            self.last_phase = self.status;
            self.phase_started_at = now;
            self.rate_samples.clear();
        }

        let pid_elapsed = if matches!(
            self.status,
            BuildStatus::Initializing | BuildStatus::Analyzing | BuildStatus::Compiling
        ) {
            file_age_secs(&self.cfg.progress_pid_file)
        } else {
            None
        };

        self.elapsed_secs = if let Some(age) = pid_elapsed {
            age
        } else if self.status.is_working() {
            now.duration_since(self.phase_started_at).as_secs_f64()
        } else {
            now.duration_since(self.started_at).as_secs_f64()
        };

        if self.status == BuildStatus::Compiling && self.total > SOONG_ANALYSIS_MAX_TOTAL {
            // Only reset window if `current` decreases; never reset when Siso prunes `total`.
            if self
                .rate_samples
                .back()
                .map(|(_, c)| *c > self.current)
                .unwrap_or(false)
            {
                self.rate_samples.clear();
            }
            self.rate_samples.push_back((now, self.current));
            while let Some((t, _)) = self.rate_samples.front() {
                if now.duration_since(*t) > Duration::from_secs(RATE_WINDOW_SECS) {
                    self.rate_samples.pop_front();
                } else {
                    break;
                }
            }
            if let (Some((t0, c0)), Some((t1, c1))) =
                (self.rate_samples.front(), self.rate_samples.back())
            {
                let dt = t1.duration_since(*t0).as_secs_f64();
                let dc = c1.saturating_sub(*c0);
                if dt >= 3.0 && dc > 0 {
                    let rate_sec = dc as f64 / dt;
                    self.rate_per_min = Some(rate_sec * 60.0);
                    let rem = self.total.saturating_sub(self.current);
                    self.eta_secs = Some((rem as f64 / rate_sec).round() as u64);
                } else {
                    self.rate_per_min = None;
                    self.eta_secs = None;
                }
            }
        } else {
            self.rate_per_min = None;
            self.eta_secs = None;
        }
    }

    pub fn compile_percent(&self) -> f64 {
        if self.total <= SOONG_ANALYSIS_MAX_TOTAL {
            0.0
        } else {
            (self.current as f64 * 100.0 / self.total as f64).clamp(0.0, 100.0)
        }
    }

    pub fn blink_on(&self) -> bool {
        (self.tick_count % 2) == 0
    }

    pub fn effective_psi(&self) -> Option<f64> {
        self.mem_guard.psi_full.or(self.mem.psi_full)
    }
}

fn file_age_secs(path: &Path) -> Option<f64> {
    let mt = fs::metadata(path).ok()?.modified().ok()?;
    let age = SystemTime::now().duration_since(mt).ok()?.as_secs_f64();
    if age < 86_400.0 {
        Some(age)
    } else {
        None
    }
}

fn build_stage_label(device: &str) -> String {
    let stage = env::var("STAGE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let dev = device.trim();
    match (stage, !dev.is_empty()) {
        (Some(st), true) => format!("STAGE {st} · arm64 · {dev}"),
        (Some(st), false) => format!("STAGE {st} · arm64"),
        (None, true) => format!("arm64 · {dev}"),
        (None, false) => "arm64".into(),
    }
}

fn read_hostname() -> String {
    if let Ok(h) = env::var("HUD_HOST").or_else(|_| env::var("BUILD_HOSTNAME")) {
        let trimmed = h.trim();
        if !trimmed.is_empty() {
            return trimmed.chars().take(28).collect();
        }
    }
    fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().chars().take(28).collect())
        .unwrap_or_else(|_| "RUNNER".into())
}

fn read_cpu_snapshot() -> Option<CpuSnapshot> {
    let raw = fs::read_to_string("/proc/stat").ok()?;
    let line = raw.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }
    let vals: Vec<u64> = parts.take(8).filter_map(|p| p.parse().ok()).collect();
    if vals.len() < 4 {
        return None;
    }
    let total: u64 = vals.iter().sum();
    let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
    Some(CpuSnapshot { total, idle })
}

fn read_int_file(path: &Path) -> Option<u64> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if trimmed == "max" {
        return None;
    }
    trimmed.parse().ok()
}

fn read_psi_full(path: &Path) -> Option<f64> {
    let raw = fs::read_to_string(path).ok()?;
    for line in raw.lines() {
        if line.starts_with("full ") {
            for tok in line.split_whitespace() {
                if let Some(v) = tok.strip_prefix("avg10=") {
                    if let Ok(parsed) = v.parse::<f64>() {
                        return Some(parsed);
                    }
                }
            }
        }
    }
    None
}

fn detect_build_cgroup() -> Option<PathBuf> {
    if let Ok(explicit) = env::var("HUD_CGROUP") {
        let p = PathBuf::from(explicit.trim());
        if p.join("memory.current").exists() {
            return Some(p);
        }
    }
    let blossom = PathBuf::from("/sys/fs/cgroup/blossombuild");
    if blossom.join("memory.current").exists() {
        return Some(blossom);
    }
    None
}

fn read_memory() -> MemStats {
    let mut map: HashMap<String, u64> = HashMap::new();
    if let Ok(raw) = fs::read_to_string("/proc/meminfo") {
        for line in raw.lines() {
            if let Some((k, rest)) = line.split_once(':') {
                if let Some(kb) = rest
                    .split_whitespace()
                    .next()
                    .and_then(|v| v.parse::<u64>().ok())
                {
                    map.insert(k.to_string(), kb * 1024);
                }
            }
        }
    }

    let ram_total = map.get("MemTotal").copied().unwrap_or(0);
    let avail = map
        .get("MemAvailable")
        .or_else(|| map.get("MemFree"))
        .copied()
        .unwrap_or(0);
    let ram_used = ram_total.saturating_sub(avail);
    let swap_total = map.get("SwapTotal").copied().unwrap_or(0);
    let swap_used = swap_total.saturating_sub(map.get("SwapFree").copied().unwrap_or(0));

    let mut cg_used = None;
    let mut cg_high = None;
    let mut psi_full = None;

    if let Some(cg) = detect_build_cgroup() {
        cg_used = read_int_file(&cg.join("memory.current"));
        cg_high = read_int_file(&cg.join("memory.high"))
            .or_else(|| read_int_file(&cg.join("memory.max")))
            .filter(|&v| v > 0 && v < (1u64 << 60));
        psi_full = read_psi_full(&cg.join("memory.pressure"));
    }
    if psi_full.is_none() {
        psi_full = read_psi_full(Path::new("/proc/pressure/memory"));
    }

    MemStats {
        ram_used,
        ram_total,
        swap_used,
        swap_total,
        cg_used,
        cg_high,
        psi_full,
    }
}

fn read_disk_stats(path: &Path) -> DiskStats {
    let target = if path.exists() { path } else { Path::new("/") };
    let Ok(cpath) = CString::new(target.as_os_str().as_bytes()) else {
        return DiskStats::default();
    };
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(cpath.as_ptr(), &mut st) };
    if rc != 0 {
        return DiskStats::default();
    }
    let frsize = st.f_frsize as u64;
    let total = (st.f_blocks as u64).saturating_mul(frsize);
    let free = (st.f_bavail as u64).saturating_mul(frsize);
    let used = total.saturating_sub(free);
    DiskStats { used, total, free }
}

fn read_mem_log(path: &Path) -> MemGuardInfo {
    let Ok(mut file) = File::open(path) else {
        return MemGuardInfo::default();
    };
    let Ok(meta) = file.metadata() else {
        return MemGuardInfo::default();
    };
    let len = meta.len();
    let start = len.saturating_sub(16_384);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return MemGuardInfo::default();
    }
    let mut raw = Vec::new();
    if file.read_to_end(&mut raw).is_err() {
        return MemGuardInfo::default();
    }
    let text = String::from_utf8_lossy(&raw);
    let mut lines = text.lines();
    if start > 0 {
        let _ = lines.next(); // discard partial first line after mid-file seek
    }

    let mut info = MemGuardInfo::default();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.starts_with("!!!") {
            info.kill_alert = Some(trimmed.to_string());
            continue;
        }
        if trimmed.contains("avail=") && trimmed.contains("swapfree=") {
            for tok in trimmed.split_whitespace() {
                if let Some(rest) = tok.strip_prefix("swapfree=") {
                    if let Some((free_s, tot_s)) = rest.split_once('/') {
                        let free_mb = parse_mb(free_s);
                        let tot_mb = parse_mb(tot_s);
                        if let (Some(f), Some(t)) = (free_mb, tot_mb) {
                            info.swap_used_mb = Some(t.saturating_sub(f));
                            info.swap_total_mb = Some(t);
                        }
                    }
                } else if let Some(rest) = tok.strip_prefix("psi_full=") {
                    if let Ok(v) = rest.parse::<f64>() {
                        info.psi_full = Some(v);
                    }
                } else if let Some(rest) = tok.strip_prefix("top=") {
                    info.top_proc = Some(rest.to_string());
                }
            }
        }
    }
    info
}

fn parse_mb(s: &str) -> Option<u64> {
    s.trim_end_matches("MB")
        .trim_end_matches("MiB")
        .trim()
        .parse::<u64>()
        .ok()
}

fn read_varint(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    let mut shift = 0u32;
    while *pos < data.len() && shift <= 63 {
        let byte = data[*pos];
        *pos += 1;
        value |= u64::from(byte & 0x7F) << shift;
        if byte < 0x80 {
            return Some(value);
        }
        shift += 7;
    }
    None
}

fn read_progress_pb(path: &Path) -> Option<(u64, u64)> {
    let raw = fs::read(path).ok()?;
    let mut pos = 0usize;
    let mut f1 = None;
    let mut f2 = None;

    while pos < raw.len() {
        let tag = read_varint(&raw, &mut pos)?;
        let field = tag >> 3;
        let wire = tag & 7;
        if field == 0 {
            return None;
        }
        match wire {
            0 => {
                let v = read_varint(&raw, &mut pos)?;
                if field == 1 {
                    f1 = Some(v);
                } else if field == 2 {
                    f2 = Some(v);
                }
            }
            1 => pos = pos.checked_add(8)?,
            2 => {
                let len = read_varint(&raw, &mut pos)? as usize;
                pos = pos.checked_add(len)?;
            }
            5 => pos = pos.checked_add(4)?,
            _ => return None,
        }
        if pos > raw.len() {
            return None;
        }
    }

    if f1.is_some() || f2.is_some() {
        Some((f1.unwrap_or(0), f2.unwrap_or(0)))
    } else {
        None
    }
}

fn read_fresh_status(status_file: &Path, build_log: &Path, pb_path: &Path) -> Option<String> {
    let text = fs::read_to_string(status_file)
        .ok()?
        .trim()
        .to_ascii_lowercase();
    if text.is_empty() {
        return None;
    }
    if let Ok(st) = fs::metadata(status_file).and_then(|m| m.modified()) {
        for newer_ref in [build_log, pb_path] {
            if let Ok(rt) = fs::metadata(newer_ref).and_then(|m| m.modified()) {
                if st < rt {
                    return None;
                }
            }
        }
    }
    Some(text)
}

fn detect_proc_phase() -> Option<BuildStatus> {
    let entries = fs::read_dir("/proc").ok()?;
    let mut found_init = false;
    let mut found_sync = false;
    let mut found_unpack = false;
    let mut found_pack = false;
    let mut found_upload = false;

    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(comm) = fs::read_to_string(entry.path().join("comm")) else {
            continue;
        };
        let c = comm.trim().to_ascii_lowercase();
        if c == "soong_build" || c == "soong_ui" || c == "siso" || c == "ninja" || c == "kati" {
            found_init = true;
        } else if c == "repo" || c == "git-remote-http" {
            found_sync = true;
        } else if c == "rclone" {
            found_upload = true;
        } else if c == "bash" || c == "sh" || c == "tar" || c == "zstd" {
            if let Ok(raw_cmd) = fs::read(entry.path().join("cmdline")) {
                let cmd = String::from_utf8_lossy(&raw_cmd).to_ascii_lowercase();
                if cmd.contains("unpack-out") {
                    found_unpack = true;
                } else if cmd.contains("pack-out") {
                    found_pack = true;
                } else if cmd.contains("telegram-upload") || cmd.contains("sourceforge-upload") {
                    found_upload = true;
                } else if cmd.contains("sync.sh") {
                    found_sync = true;
                }
            }
        }
    }

    if found_init {
        Some(BuildStatus::Initializing)
    } else if found_upload {
        Some(BuildStatus::Uploading)
    } else if found_pack {
        Some(BuildStatus::Packing)
    } else if found_unpack {
        Some(BuildStatus::Unpacking)
    } else if found_sync {
        Some(BuildStatus::Syncing)
    } else {
        None
    }
}

fn detect_build_meta(rom_root: &Path, out_dir: &Path) -> (String, String, Option<String>) {
    let mut soong_target = String::new();
    let mut soong_file = None;

    if let Ok(entries) = fs::read_dir(out_dir.join("soong")) {
            let mut newest = None;
            let mut legacy_vars = None;
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name == "soong.variables" {
                    legacy_vars = Some(entry.path());
                    continue;
                }
                if let Some(prod) = name
                    .strip_prefix("soong.")
                    .and_then(|s| s.strip_suffix(".variables"))
                {
                    if prod.is_empty() {
                        continue;
                    }
                    if let Ok(m) = entry.metadata().and_then(|m| m.modified()) {
                        if newest.map(|t| m > t).unwrap_or(true) {
                            newest = Some(m);
                            soong_target = prod.to_string();
                            soong_file = Some(entry.path());
                        }
                    }
                }
            }
    
            // Android 13 and older write un-suffixed `out/soong/soong.variables`
            if soong_file.is_none() {
                if let Some(path) = legacy_vars {
                    if let Ok(raw) = fs::read_to_string(&path) {
                        for line in raw.lines() {
                            if line.contains("\"DeviceProduct\"") {
                                if let Some((_, rhs)) = line.split_once(':') {
                                    let v = rhs.trim().trim_matches(|c| c == ',' || c == '"');
                                    if !v.is_empty() {
                                        soong_target = v.to_string();
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    soong_file = Some(path);
                }
            }
        }

    let target = ["HUD_TARGET", "LUNCH_TARGET", "BUILD_TARGET", "ROM_PRODUCT"]
        .iter()
        .find_map(|k| {
            env::var(k)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })
        .or_else(|| (!soong_target.is_empty()).then_some(soong_target.clone()))
        .unwrap_or_else(|| "AOSP_BUILD".into());

    let device = env::var("DEVICE")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            let basis = if !soong_target.is_empty() {
                &soong_target
            } else {
                &target
            };
            basis
                .split_once('_')
                .map(|(_, rest)| {
                    rest.split('-')
                        .next()
                        .unwrap_or("")
                        .split('.')
                        .next()
                        .unwrap_or("")
                        .to_string()
                })
                .unwrap_or_default()
        });

    let ver = detect_android_version(rom_root, soong_file.as_deref());
    (target, device, ver)
}

fn detect_android_version(rom_root: &Path, soong_vars: Option<&Path>) -> Option<String> {
    if let Ok(v) = env::var("ROM_VERSION") {
        let t = v.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(p) = soong_vars {
        if let Ok(raw) = fs::read_to_string(p) {
            for line in raw.lines() {
                if line.contains("\"Platform_version_name\"") {
                    if let Some((_, rhs)) = line.split_once(':') {
                        let v = rhs.trim().trim_matches(|c| c == ',' || c == '"');
                        if !v.is_empty() && v.len() <= 8 {
                            return Some(v.to_string());
                        }
                    }
                }
            }
        }
    }
    let mk = rom_root.join("src/build/make/core/version_defaults.mk");
    if let Ok(raw) = fs::read_to_string(mk) {
        for line in raw.lines() {
            let t = line.trim();
            if let Some(rest) = t
                .strip_prefix("PLATFORM_VERSION_LAST_STABLE")
                .or_else(|| t.strip_prefix("PLATFORM_VERSION."))
            {
                if let Some((_, rhs)) = rest.split_once(":=") {
                    let v = rhs.trim();
                    if !v.is_empty() {
                        return Some(v.to_string());
                    }
                }
            }
        }
    }
    None
}

fn find_latest_zip(out_dir: &Path, device: &str) -> Option<(String, u64)> {
    if device.is_empty() {
        return None;
    }
    let dir = out_dir.join("target/product").join(device);
    let entries = fs::read_dir(dir).ok()?;
    let mut best = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".zip") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if !meta.is_file() {
                continue;
            }
            if let Ok(mt) = meta.modified() {
                if best.as_ref().map(|(t, _, _)| mt > *t).unwrap_or(true) {
                    best = Some((mt, name, meta.len()));
                }
            }
        }
    }
    best.map(|(_, name, size)| (name, size))
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for nc in chars.by_ref() {
                if ('@'..='~').contains(&nc) {
                    break;
                }
            }
        } else if !c.is_control() || c == ' ' {
            out.push(c);
        }
    }
    out
}

/// Matches `[ 67% 200/296]` or `[  0% 41/172970]` anywhere in a log line.
fn parse_any_bracket_progress(line: &str) -> Option<(u64, u64)> {
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find(']') else {
            break;
        };
        let inside = &rest[..close];
        if inside.contains('%') {
            for tok in inside.split_whitespace() {
                if let Some((a, b)) = tok.split_once('/') {
                    if let (Ok(cur), Ok(tot)) = (a.parse::<u64>(), b.parse::<u64>()) {
                        if tot > 0 {
                            return Some((cur, tot));
                        }
                    }
                }
            }
        }
        rest = &rest[close + 1..];
    }
    None
}

pub fn fmt_gib_num(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

pub fn fmt_bytes_short(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    for unit in UNITS {
        if v < 1024.0 || *unit == "TB" {
            return if *unit == "B" || *unit == "KB" {
                format!("{v:.0} {unit}")
            } else {
                format!("{v:.1} {unit}")
            };
        }
        v /= 1024.0;
    }
    format!("{v:.1} TB")
}

pub fn fmt_clock(secs: f64) -> String {
    let total = secs.max(0.0);
    let h = (total / 3600.0) as u64;
    let m = ((total % 3600.0) / 60.0) as u64;
    let s = total % 60.0;
    if h > 0 {
        format!("{h:02}:{m:02}:{:02}", s as u64)
    } else {
        format!("{m:02}:{s:04.1}")
    }
}

pub fn fmt_eta(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn fmt_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
