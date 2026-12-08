use std::path::Path;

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
    pub process_memory_bytes: Option<u64>,
    pub process_cpu_percent: Option<f32>,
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

/// Collect system info. Blocks ~200ms to measure CPU usage; call from a blocking task.
pub fn collect(app_version: &str, data_dir: &Path, uptime_seconds: u64) -> AppResult<SystemInfo> {
    let mut sys = System::new().map_err(|e| AppError::Internal(format!("sysinfo: {e}")))?;
    sys.refresh_memory();
    sys.refresh_cpu_usage();
    let pid = Pid::from_u32(std::process::id());
    let refresh_process = |sys: &mut System| {
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
    };
    refresh_process(&mut sys);
    std::thread::sleep(
        sysinfo::MINIMUM_CPU_UPDATE_INTERVAL.max(std::time::Duration::from_millis(200)),
    );
    sys.refresh_cpu_usage();
    refresh_process(&mut sys);

    let process = sys.process(pid);

    Ok(SystemInfo {
        app_version: app_version.to_string(),
        os_name: System::name().unwrap_or_else(|_| std::env::consts::OS.to_string()),
        os_version: System::os_version().unwrap_or_default(),
        kernel_version: System::kernel_version().unwrap_or_default(),
        arch: std::env::consts::ARCH.to_string(),
        hostname: System::host_name().ok(),
        cpu_count: sys.cpus().len(),
        cpu_usage_percent: sys.global_cpu_usage(),
        total_memory_bytes: sys.total_memory(),
        used_memory_bytes: sys.used_memory(),
        process_memory_bytes: process.map(|p| p.memory()),
        process_cpu_percent: process.map(|p| p.cpu_usage()),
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
