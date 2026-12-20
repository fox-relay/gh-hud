use std::collections::{HashMap, VecDeque};
use std::env;
use std::ffi::{CStr, CString};
use std::fs;
use std::net::Ipv4Addr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HISTORY_CAP: usize = 80;
const SPECTRUM_CAP: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    Cpu,
    Mem,
}

#[derive(Clone, Default)]
pub struct HostInfo {
    pub hostname: String,
    pub os_name: String,
    pub kernel: String,
    pub cpu_model: String,
    pub ip_addr: String,
    pub cores: usize,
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
    pub read_bps: f64,
    pub write_bps: f64,
}

#[derive(Clone, Default)]
pub struct NetStats {
    pub rx_bps: f64,
    pub tx_bps: f64,
}

#[derive(Clone, Default)]
pub struct TaskCounts {
    pub total: usize,
    pub threads: u64,
    pub running: usize,
    pub sleeping: usize,
}

#[derive(Clone)]
pub struct ProcRow {
    pub pid: u32,
    pub user: String,
    pub state: char,
    pub threads: u64,
    pub cpu_pct: f64,
    pub mem_pct: f64,
    pub res_bytes: u64,
    pub read_bps: Option<f64>,
    pub write_bps: Option<f64>,
    pub command: String,
}

#[derive(Clone, Copy)]
struct CpuSnap {
    total: u64,
    idle: u64,
}

pub struct SysState {
    pub host: HostInfo,
    pub uptime_secs: u64,
    pub utc_clock: String,
    pub cpu_pct: f64,
    pub load_1m: f64,
    pub mem: MemStats,
    pub disk: DiskStats,
    pub net: NetStats,
    pub tasks: TaskCounts,
    pub procs: Vec<ProcRow>,
    pub sort_mode: SortMode,

    pub cpu_spectrum: VecDeque<f64>,
    pub mem_history: VecDeque<f64>,
    pub swap_history: VecDeque<f64>,

    graphs_active: bool,
    has_cpu_sample: bool,
    disk_path: PathBuf,
    clk_tck: f64,
    page_size: u64,
    uid_map: HashMap<u32, String>,
    last_cpu: Option<CpuSnap>,
    last_disk_io: Option<(Instant, u64, u64)>,
    last_net_io: Option<(Instant, u64, u64)>,
    last_proc_scan: Instant,
    proc_cpu_cache: HashMap<u32, (u64, u64)>,
    proc_io_cache: HashMap<u32, (u64, u64)>,
}

impl SysState {
    pub fn new() -> Self {
        let rom_root =
            PathBuf::from(env::var("ROM_ROOT").unwrap_or_else(|_| "/home/runner/rom".into()));
        let disk_path = if rom_root.exists() {
            rom_root
        } else {
            PathBuf::from("/")
        };
        let clk_tck = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f64;
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as u64;

        let mut host = read_host_info();
        if host.cores == 0 {
            host.cores = 1;
        }

        let mut s = Self {
            host,
            uptime_secs: 0,
            utc_clock: format_utc_now(),
            cpu_pct: 0.0,
            load_1m: 0.0,
            mem: MemStats::default(),
            disk: DiskStats::default(),
            net: NetStats::default(),
            tasks: TaskCounts::default(),
            procs: Vec::new(),
            sort_mode: SortMode::Cpu,
            cpu_spectrum: VecDeque::with_capacity(SPECTRUM_CAP + 1),
            mem_history: VecDeque::with_capacity(HISTORY_CAP + 1),
            swap_history: VecDeque::with_capacity(HISTORY_CAP + 1),
            graphs_active: false,
            has_cpu_sample: false,
            disk_path,
            clk_tck,
            page_size,
            uid_map: load_uid_map(),
            last_cpu: read_cpu_snap(),
            last_disk_io: None,
            last_net_io: None,
            last_proc_scan: Instant::now() - Duration::from_secs(10),
            proc_cpu_cache: HashMap::new(),
            proc_io_cache: HashMap::new(),
        };
        s.poll_fast();
        s.poll_procs();
        s
    }

    pub fn activate_graphs(&mut self) {
        if !self.graphs_active {
            self.graphs_active = true;
            self.cpu_spectrum.clear();
            self.mem_history.clear();
            self.swap_history.clear();
            if self.has_cpu_sample {
                self.cpu_spectrum.push_back(self.cpu_pct);
            }
            self.mem_history.push_back(self.mem_pct());
            self.swap_history.push_back(self.swap_pct());
        }
    }

    pub fn poll_fast(&mut self) {
        let now = Instant::now();
        self.utc_clock = format_utc_now();
        self.uptime_secs = read_uptime();

        if let Some(l1) = read_loadavg_1m() {
            self.load_1m = l1;
        }

        if let Some(cur) = read_cpu_snap() {
            if let Some(prev) = self.last_cpu {
                let dt = cur.total.saturating_sub(prev.total);
                let di = cur.idle.saturating_sub(prev.idle);
                if dt > 0 {
                    self.cpu_pct =
                        ((dt.saturating_sub(di)) as f64 * 100.0 / dt as f64).clamp(0.0, 100.0);
                    self.has_cpu_sample = true;
                    if self.graphs_active {
                        if self.cpu_spectrum.len() >= SPECTRUM_CAP {
                            self.cpu_spectrum.pop_front();
                        }
                        self.cpu_spectrum.push_back(self.cpu_pct);
                    }
                }
            }
            self.last_cpu = Some(cur);
        }

        self.mem = read_memory();
        if self.graphs_active {
            let mem_pct = self.mem_pct();
            let swp_pct = self.swap_pct();
            if self.mem_history.len() >= HISTORY_CAP {
                self.mem_history.pop_front();
            }
            self.mem_history.push_back(mem_pct);
            if self.swap_history.len() >= HISTORY_CAP {
                self.swap_history.pop_front();
            }
            self.swap_history.push_back(swp_pct);
        }

        let (used, total) = read_disk_usage(&self.disk_path);
        self.disk.used = used;
        self.disk.total = total;

        if let Some((r_bytes, w_bytes)) = read_disk_io_bytes() {
            if let Some((pt, pr, pw)) = self.last_disk_io {
                let dt = now.duration_since(pt).as_secs_f64();
                if dt > 0.1 {
                    self.disk.read_bps = r_bytes.saturating_sub(pr) as f64 / dt;
                    self.disk.write_bps = w_bytes.saturating_sub(pw) as f64 / dt;
                }
            }
            self.last_disk_io = Some((now, r_bytes, w_bytes));
        }

        if let Some((rx, tx)) = read_net_bytes() {
            if let Some((pt, prx, ptx)) = self.last_net_io {
                let dt = now.duration_since(pt).as_secs_f64();
                if dt > 0.1 {
                    self.net.rx_bps = rx.saturating_sub(prx) as f64 / dt;
                    self.net.tx_bps = tx.saturating_sub(ptx) as f64 / dt;
                }
            }
            self.last_net_io = Some((now, rx, tx));
        }
    }

    pub fn poll_procs(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_proc_scan).as_secs_f64().max(0.1);
        self.last_proc_scan = now;

        let Ok(entries) = fs::read_dir("/proc") else {
            return;
        };

        let ram_total = self.mem.ram_total.max(1) as f64;
        let mut next_cpu_cache = HashMap::new();
        let mut next_io_cache = HashMap::new();
        let mut counts = TaskCounts::default();
        let mut rows = Vec::new();

        for entry in entries.flatten() {
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let pdir = entry.path();
            let Ok(stat) = fs::read_to_string(pdir.join("stat")) else {
                continue;
            };
            let (Some(l), Some(r)) = (stat.find('('), stat.rfind(')')) else {
                continue;
            };
            if r <= l {
                continue;
            }
            let comm = &stat[l + 1..r];
            let fields: Vec<&str> = stat[r + 2..].split_whitespace().collect();
            if fields.len() < 22 {
                continue;
            }

            let state = fields[0].chars().next().unwrap_or('?');
            let utime: u64 = fields[11].parse().unwrap_or(0);
            let stime: u64 = fields[12].parse().unwrap_or(0);
            let threads: u64 = fields[17].parse().unwrap_or(1);
            let start_time: u64 = fields[19].parse().unwrap_or(0);
            let rss_pages: u64 = fields[21].parse().unwrap_or(0);
            let res_bytes = rss_pages.saturating_mul(self.page_size);

            counts.total += 1;
            counts.threads += threads;
            match state {
                'R' => counts.running += 1,
                'S' | 'I' | 'D' => counts.sleeping += 1,
                _ => {}
            }

            let ticks = utime.saturating_add(stime);
            let cpu_pct = if let Some(&(prev_start, prev_ticks)) = self.proc_cpu_cache.get(&pid) {
                if prev_start == start_time {
                    ticks.saturating_sub(prev_ticks) as f64 * 100.0 / (self.clk_tck * dt)
                } else {
                    0.0
                }
            } else {
                0.0
            };
            next_cpu_cache.insert(pid, (start_time, ticks));

            let mem_pct = (res_bytes as f64 * 100.0 / ram_total).clamp(0.0, 100.0);
            if cpu_pct < 0.05 && res_bytes < 4 * 1024 * 1024 && state != 'R' {
                continue;
            }

            let user = read_proc_user(&pdir, &self.uid_map);
            let command = read_proc_cmdline(&pdir, comm);
            let (read_bps, write_bps) = if let Some((rb, wb)) = read_proc_io(&pdir) {
                let rates = if let Some(&(prb, pwb)) = self.proc_io_cache.get(&pid) {
                    (
                        Some(rb.saturating_sub(prb) as f64 / dt),
                        Some(wb.saturating_sub(pwb) as f64 / dt),
                    )
                } else {
                    (Some(0.0), Some(0.0))
                };
                next_io_cache.insert(pid, (rb, wb));
                rates
            } else {
                (None, None)
            };

            rows.push(ProcRow {
                pid,
                user,
                state,
                threads,
                cpu_pct,
                mem_pct,
                res_bytes,
                read_bps,
                write_bps,
                command,
            });
        }

        self.proc_cpu_cache = next_cpu_cache;
        self.proc_io_cache = next_io_cache;
        self.tasks = counts;
        self.procs = rows;
        self.sort_procs();
    }

    pub fn sort_procs(&mut self) {
        match self.sort_mode {
            SortMode::Cpu => self.procs.sort_by(|a, b| {
                b.cpu_pct
                    .partial_cmp(&a.cpu_pct)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.res_bytes.cmp(&a.res_bytes))
            }),
            SortMode::Mem => self.procs.sort_by(|a, b| {
                b.res_bytes.cmp(&a.res_bytes).then_with(|| {
                    b.cpu_pct
                        .partial_cmp(&a.cpu_pct)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
            }),
        }
        self.procs.truncate(24);
    }

    pub fn mem_pct(&self) -> f64 {
        if self.mem.ram_total == 0 {
            0.0
        } else {
            (self.mem.ram_used as f64 * 100.0 / self.mem.ram_total as f64).clamp(0.0, 100.0)
        }
    }

    pub fn swap_pct(&self) -> f64 {
        if self.mem.swap_total == 0 {
            0.0
        } else {
            (self.mem.swap_used as f64 * 100.0 / self.mem.swap_total as f64).clamp(0.0, 100.0)
        }
    }

    pub fn disk_pct(&self) -> f64 {
        if self.disk.total == 0 {
            0.0
        } else {
            (self.disk.used as f64 * 100.0 / self.disk.total as f64).clamp(0.0, 100.0)
        }
    }

    pub fn load_pct(&self) -> f64 {
        (self.load_1m * 100.0 / self.host.cores.max(1) as f64).clamp(0.0, 999.0)
    }
}

fn read_host_info() -> HostInfo {
    let hostname = fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "linux".into());
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "Linux".into());

    let mut os_name = "Linux".to_string();
    if let Ok(raw) = fs::read_to_string("/etc/os-release") {
        for line in raw.lines() {
            if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
                os_name = v.trim().trim_matches('"').to_string();
                break;
            }
        }
    }

    let mut cpu_model = String::new();
    let mut cores = 0usize;
    if let Ok(raw) = fs::read_to_string("/proc/cpuinfo") {
        for line in raw.lines() {
            if line.starts_with("processor") {
                cores += 1;
            } else if cpu_model.is_empty() && line.starts_with("model name") {
                if let Some((_, rhs)) = line.split_once(':') {
                    cpu_model = rhs.split_whitespace().collect::<Vec<_>>().join(" ");
                }
            }
        }
    }
    if cpu_model.is_empty() {
        cpu_model = format!("{cores}x CPU");
    }

    HostInfo {
        hostname,
        os_name,
        kernel,
        cpu_model,
        ip_addr: read_primary_ipv4().unwrap_or_else(|| "127.0.0.1".into()),
        cores,
    }
}

fn read_primary_ipv4() -> Option<String> {
    let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut addrs) } != 0 {
        return None;
    }

    let mut preferred = None;
    let mut fallback = None;
    let mut cur = addrs;

    while !cur.is_null() {
        let ifa = unsafe { &*cur };
        if !ifa.ifa_addr.is_null() {
            let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
            let flags = ifa.ifa_flags;
            let is_up = (flags & libc::IFF_UP as u32) != 0;
            let is_lo = (flags & libc::IFF_LOOPBACK as u32) != 0;
            if is_up && !is_lo && family == libc::AF_INET {
                let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)).to_string();
                let name = if !ifa.ifa_name.is_null() {
                    unsafe { CStr::from_ptr(ifa.ifa_name) }
                        .to_string_lossy()
                        .into_owned()
                } else {
                    String::new()
                };
                if preferred.is_none()
                    && !name.starts_with("docker")
                    && !name.starts_with("br-")
                    && !name.starts_with("veth")
                    && !name.starts_with("tailscale")
                {
                    preferred = Some(ip);
                } else if fallback.is_none() {
                    fallback = Some(ip);
                }
            }
        }
        cur = ifa.ifa_next;
    }

    unsafe { libc::freeifaddrs(addrs) };
    preferred.or(fallback)
}

fn read_uptime() -> u64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|v| v.max(0.0) as u64)
        .unwrap_or(0)
}

fn read_loadavg_1m() -> Option<f64> {
    fs::read_to_string("/proc/loadavg")
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn read_cpu_snap() -> Option<CpuSnap> {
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
    Some(CpuSnap { total, idle })
}

fn read_int_file(path: &Path) -> Option<u64> {
    let raw = fs::read_to_string(path).ok()?;
    let t = raw.trim();
    if t == "max" {
        return None;
    }
    t.parse().ok()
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

    let cg = env::var("HUD_CGROUP")
        .ok()
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.join("memory.current").exists())
        .or_else(|| {
            let p = PathBuf::from("/sys/fs/cgroup/blossombuild");
            p.join("memory.current").exists().then_some(p)
        });

    let mut cg_used = None;
    let mut cg_high = None;
    let mut psi_full = None;

    if let Some(p) = cg {
        cg_used = read_int_file(&p.join("memory.current"));
        cg_high = read_int_file(&p.join("memory.high"))
            .or_else(|| read_int_file(&p.join("memory.max")))
            .filter(|&v| v > 0 && v < (1u64 << 60));
        psi_full = read_psi_full(&p.join("memory.pressure"));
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

fn read_disk_usage(path: &Path) -> (u64, u64) {
    let target = if path.exists() { path } else { Path::new("/") };
    let Ok(cpath) = CString::new(target.as_os_str().as_bytes()) else {
        return (0, 0);
    };
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cpath.as_ptr(), &mut st) } != 0 {
        return (0, 0);
    }
    let frsize = st.f_frsize as u64;
    let total = (st.f_blocks as u64).saturating_mul(frsize);
    let free = (st.f_bavail as u64).saturating_mul(frsize);
    (total.saturating_sub(free), total)
}

fn is_whole_disk(name: &str) -> bool {
    if name.starts_with("loop") || name.starts_with("ram") || name.starts_with("zram") {
        return false;
    }
    if name.starts_with("nvme") || name.starts_with("mmcblk") {
        return !name.contains('p');
    }
    if name.starts_with("sd") || name.starts_with("vd") || name.starts_with("xvd") {
        return !name.chars().last().map(|c| c.is_ascii_digit()).unwrap_or(false);
    }
    false
}

fn read_disk_io_bytes() -> Option<(u64, u64)> {
    let raw = fs::read_to_string("/proc/diskstats").ok()?;
    let mut read_sectors = 0u64;
    let mut write_sectors = 0u64;
    for line in raw.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 10 {
            continue;
        }
        if !is_whole_disk(parts[2]) {
            continue;
        }
        read_sectors = read_sectors.saturating_add(parts[5].parse().unwrap_or(0));
        write_sectors = write_sectors.saturating_add(parts[9].parse().unwrap_or(0));
    }
    Some((read_sectors * 512, write_sectors * 512))
}

fn read_net_bytes() -> Option<(u64, u64)> {
    let raw = fs::read_to_string("/proc/net/dev").ok()?;
    let mut rx = 0u64;
    let mut tx = 0u64;
    for line in raw.lines().skip(2) {
        let Some((iface, rest)) = line.split_once(':') else {
            continue;
        };
        if iface.trim() == "lo" {
            continue;
        }
        let parts: Vec<&str> = rest.split_whitespace().collect();
        if parts.len() >= 9 {
            rx = rx.saturating_add(parts[0].parse().unwrap_or(0));
            tx = tx.saturating_add(parts[8].parse().unwrap_or(0));
        }
    }
    Some((rx, tx))
}

fn load_uid_map() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    if let Ok(raw) = fs::read_to_string("/etc/passwd") {
        for line in raw.lines() {
            let mut parts = line.split(':');
            let Some(name) = parts.next() else { continue };
            let _ = parts.next();
            if let Some(uid) = parts.next().and_then(|u| u.parse::<u32>().ok()) {
                map.insert(uid, name.to_string());
            }
        }
    }
    map
}

fn read_proc_user(pdir: &Path, uid_map: &HashMap<u32, String>) -> String {
    if let Ok(raw) = fs::read_to_string(pdir.join("status")) {
        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(uid) = rest.split_whitespace().next().and_then(|u| u.parse::<u32>().ok())
                {
                    return uid_map
                        .get(&uid)
                        .cloned()
                        .unwrap_or_else(|| uid.to_string());
                }
            }
        }
    }
    "?".into()
}

fn read_proc_cmdline(pdir: &Path, comm: &str) -> String {
    if let Ok(raw) = fs::read(pdir.join("cmdline")) {
        if !raw.is_empty() {
            let s = raw
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .collect::<Vec<_>>()
                .join(" ");
            if !s.is_empty() {
                return s;
            }
        }
    }
    format!("[{comm}]")
}

fn read_proc_io(pdir: &Path) -> Option<(u64, u64)> {
    let raw = fs::read_to_string(pdir.join("io")).ok()?;
    let mut rb = 0u64;
    let mut wb = 0u64;
    for line in raw.lines() {
        if let Some(v) = line.strip_prefix("read_bytes:") {
            rb = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("write_bytes:") {
            wb = v.trim().parse().unwrap_or(0);
        }
    }
    Some((rb, wb))
}

fn format_utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02} UTC")
}

pub fn fmt_uptime(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3600;
    let m = (secs % 3600) / 60;
    if d > 0 {
        format!("{d}d{h:02}h{m:02}m")
    } else {
        format!("{h}h{m:02}m")
    }
}

pub fn fmt_bytes_compact(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "K", "M", "G", "T"];
    let mut v = bytes as f64;
    for unit in UNITS {
        if v < 1024.0 || *unit == "T" {
            return if *unit == "B" || *unit == "K" {
                format!("{v:.0}{unit}")
            } else {
                format!("{v:.1}{unit}")
            };
        }
        v /= 1024.0;
    }
    format!("{v:.1}T")
}

pub fn fmt_rate_compact(bps: f64) -> String {
    const UNITS: &[&str] = &["B", "K", "M", "G"];
    let mut v = bps.max(0.0);
    for unit in UNITS {
        if v < 1024.0 || *unit == "G" {
            return if *unit == "B" {
                format!("{v:.0}{unit}")
            } else {
                format!("{v:.1}{unit}")
            };
        }
        v /= 1024.0;
    }
    format!("{v:.1}G")
}
