use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use sysinfo::{Disks, Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::core::{AppError, AppResult};

/// Snapshot of host + process resources. Values are measured, not estimated.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub app_version: String,
    pub os_name: String,
    pub os_version: String,
    pub kernel_version: String,
    pub arch: String,
    pub hostname: Option<String>,
    pub cpu_count: usize,
    pub cpu_usage_percent: f32,
    pub total_memory_bytes: u64,
    pub used_memory_bytes: u64,
    /// Resident memory of the app and its child processes (WebView, ffmpeg).
    pub process_memory_bytes: Option<u64>,
    /// CPU of the app and its child processes as a share of the whole machine (0-100),
    /// averaged over the last `WINDOW` samples.
    pub process_cpu_percent: Option<f32>,
    /// The same CPU in cores busy (1.0 is one core fully used).
    pub process_cpu_cores: Option<f32>,
    pub data_disk: Option<DiskInfo>,
    pub uptime_seconds: u64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskInfo {
    pub mount_point: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// Time between two samples.
const EVERY: Duration = Duration::from_secs(3);
/// Samples averaged: about the 15 s between two reads of the dashboard.
const WINDOW: usize = 5;
/// Samples between two reads of the whole process list. Reading every process of the machine is
/// what costs; in between only the app's own processes are read again.
const FULL_SCAN_EVERY: u32 = 5;
/// The sampler stops when nobody has read it for this long, and starts again on the next read.
const IDLE: Duration = Duration::from_secs(60);

#[derive(Default, Clone, Copy)]
struct Sample {
    /// Busy cores of the app and its children; sysinfo gives 100 per fully used core.
    cores: f32,
    machine_percent: f32,
    memory: u64,
}

#[derive(Default)]
struct Sampler {
    running: bool,
    last_read: Option<Instant>,
    samples: VecDeque<Sample>,
    cpu_count: usize,
}

fn sampler() -> &'static (Mutex<Sampler>, Condvar) {
    static SAMPLER: OnceLock<(Mutex<Sampler>, Condvar)> = OnceLock::new();
    SAMPLER.get_or_init(Default::default)
}

/// The app's process and every process started under it.
fn tree(sys: &System, root: Pid) -> HashSet<Pid> {
    let mut found: HashSet<Pid> = HashSet::from([root]);
    loop {
        let before = found.len();
        for (pid, process) in sys.processes() {
            // On Linux every thread is listed too; its time and memory are already the process's.
            if process.thread_kind().is_some() {
                continue;
            }
            if process.parent().is_some_and(|parent| found.contains(&parent)) {
                found.insert(*pid);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// Measures in the background, so a read never blocks and one busy moment does not decide the
/// figure. A sample covers the whole time since the previous one, not a short probe.
fn run_sampler() {
    let Ok(mut sys) = System::new() else {
        sampler().0.lock().map(|mut s| s.running = false).ok();
        return;
    };
    let root = Pid::from_u32(std::process::id());
    let kind = ProcessRefreshKind::nothing().with_cpu().with_memory();
    sys.refresh_cpu_usage();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let mut members = tree(&sys, root);
    let mut since_full = 0;
    // The first sample comes quickly so the first read has a figure; later ones span `EVERY`.
    let mut pause = sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.max(Duration::from_millis(500));
    loop {
        std::thread::sleep(pause);
        pause = EVERY;
        sys.refresh_cpu_usage();
        since_full += 1;
        if since_full >= FULL_SCAN_EVERY {
            // Finds children started since (ffmpeg) and forgets those that ended.
            since_full = 0;
            sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
            members = tree(&sys, root);
        } else {
            let known: Vec<Pid> = members.iter().copied().collect();
            sys.refresh_processes_specifics(ProcessesToUpdate::Some(&known), true, kind);
            members.retain(|pid| sys.process(*pid).is_some());
        }
        let (cores, memory) = members
            .iter()
            .filter_map(|pid| sys.process(*pid))
            .fold((0.0_f32, 0_u64), |(c, m), p| (c + p.cpu_usage() / 100.0, m + p.memory()));
        let (lock, ready) = sampler();
        let Ok(mut state) = lock.lock() else { return };
        state.cpu_count = sys.cpus().len().max(1);
        state.samples.push_back(Sample {
            cores,
            machine_percent: sys.global_cpu_usage(),
            memory,
        });
        while state.samples.len() > WINDOW {
            state.samples.pop_front();
        }
        ready.notify_all();
        if state.last_read.is_none_or(|t| t.elapsed() > IDLE) {
            state.running = false;
            state.samples.clear();
            return;
        }
    }
}

/// The averaged sample and the number of CPUs, starting the sampler when it is not running and
/// waiting briefly for its first sample.
fn averaged() -> Option<(Sample, usize)> {
    let (lock, ready) = sampler();
    let mut state = lock.lock().ok()?;
    state.last_read = Some(Instant::now());
    if !state.running {
        state.running = true;
        std::thread::Builder::new()
            .name("resource-sampler".into())
            .spawn(run_sampler)
            .ok()?;
    }
    let (state, _) = ready
        .wait_timeout_while(state, Duration::from_secs(2), |s| s.samples.is_empty())
        .ok()?;
    let n = state.samples.len();
    if n == 0 {
        return None;
    }
    let sum = state.samples.iter().fold(Sample::default(), |a, s| Sample {
        cores: a.cores + s.cores,
        machine_percent: a.machine_percent + s.machine_percent,
        memory: a.memory + s.memory,
    });
    let latest = state.samples.back().copied().unwrap_or_default();
    Some((
        Sample {
            cores: sum.cores / n as f32,
            machine_percent: sum.machine_percent / n as f32,
            // Memory is a level, not a rate: the latest figure is the right one.
            memory: latest.memory,
        },
        state.cpu_count,
    ))
}

/// Collect system info. May wait up to 2 s for the first sample; call from a blocking task.
pub fn collect(app_version: &str, data_dir: &Path, uptime_seconds: u64) -> AppResult<SystemInfo> {
    let mut sys = System::new().map_err(|e| AppError::Internal(format!("sysinfo: {e}")))?;
    sys.refresh_memory();
    let measured = averaged();
    let cpu_count = measured.map_or_else(
        || std::thread::available_parallelism().map_or(1, |n| n.get()),
        |(_, n)| n,
    );

    Ok(SystemInfo {
        app_version: app_version.to_string(),
        os_name: System::name().unwrap_or_else(|_| std::env::consts::OS.to_string()),
        os_version: System::os_version().unwrap_or_default(),
        kernel_version: System::kernel_version().unwrap_or_default(),
        arch: std::env::consts::ARCH.to_string(),
        hostname: System::host_name().ok(),
        cpu_count,
        cpu_usage_percent: measured.map_or(0.0, |(s, _)| s.machine_percent),
        total_memory_bytes: sys.total_memory(),
        used_memory_bytes: sys.used_memory(),
        process_memory_bytes: measured.map(|(s, _)| s.memory),
        process_cpu_percent: measured.map(|(s, n)| (s.cores * 100.0 / n.max(1) as f32).min(100.0)),
        process_cpu_cores: measured.map(|(s, _)| s.cores),
        data_disk: disk_for(data_dir),
        uptime_seconds,
    })
}

/// Disk holding `path`: the mount point with the longest matching prefix.
fn disk_for(path: &Path) -> Option<DiskInfo> {
    let disks = Disks::new_with_refreshed_list().ok()?;
    disks
        .iter()
        .filter(|d| path.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map(|d| DiskInfo {
            mount_point: d.mount_point().display().to_string(),
            total_bytes: d.total_space(),
            available_bytes: d.available_space(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_real_values() {
        let dir = tempfile::tempdir().unwrap();
        let info = collect("0.0.0", dir.path(), 1).unwrap();
        assert!(info.cpu_count > 0);
        assert!(info.total_memory_bytes > 0);
        assert!(!info.arch.is_empty());
        assert!(info.process_memory_bytes.is_some());
    }
}
