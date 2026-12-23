//! One background task samples resources and keeps only the latest snapshot.
//! Reads run in `spawn_blocking`; `sysinfo` and NVML objects are reused.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use sysinfo::{
    DiskRefreshKind, Disks, MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, System,
};
use tokio::sync::watch;

use super::{
    DiskRole, DiskSpace, GpuMetrics, MemoryMetrics, ProcessMetrics, ResourcesSnapshot,
    SNAPSHOT_VERSION, tree,
};

/// Sampling period while the window is visible.
pub const VISIBLE_INTERVAL: Duration = Duration::from_secs(2);
/// Sampling period while the window is minimized or hidden.
pub const HIDDEN_INTERVAL: Duration = Duration::from_secs(10);
/// While the model loads, so the growth of VRAM is visible.
pub const STARTING_INTERVAL: Duration = Duration::from_secs(1);
/// Free space changes slowly; the disk list is re-read this often.
const DISKS_INTERVAL: Duration = Duration::from_secs(30);
/// A failed NVML init is retried at most this often.
const NVML_RETRY: Duration = Duration::from_secs(60);

/// The managed server as the supervisor reports it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServerProcess {
    /// PID of the owned leader; `None` when stopped or external.
    pub pid: Option<u32>,
    /// The model is loading.
    pub starting: bool,
}

pub type EmitResources = Arc<dyn Fn(ResourcesSnapshot) + Send + Sync>;
pub type DiskLocations = Arc<dyn Fn() -> Vec<(DiskRole, PathBuf)> + Send + Sync>;
pub type IsVisible = Arc<dyn Fn() -> bool + Send + Sync>;

pub struct MonitorConfig {
    pub emit: EmitResources,
    pub disks: DiskLocations,
    pub visible: IsVisible,
    pub server: watch::Receiver<ServerProcess>,
}

/// Handle kept in Tauri state; the task lives as long as the app.
#[derive(Clone, Default)]
pub struct ResourceMonitor {
    latest: Arc<Mutex<Option<ResourcesSnapshot>>>,
}

impl ResourceMonitor {
    pub fn spawn(config: MonitorConfig) -> Self {
        let monitor = Self::default();
        let latest = Arc::clone(&monitor.latest);
        tauri::async_runtime::spawn(run(config, latest));
        monitor
    }

    /// The last sample, for the first paint before any event arrives.
    pub fn latest(&self) -> Option<ResourcesSnapshot> {
        self.latest.lock().ok().and_then(|guard| guard.clone())
    }
}

pub fn interval(server: ServerProcess, visible: bool) -> Duration {
    if server.starting {
        STARTING_INTERVAL
    } else if visible {
        VISIBLE_INTERVAL
    } else {
        HIDDEN_INTERVAL
    }
}

async fn run(mut config: MonitorConfig, latest: Arc<Mutex<Option<ResourcesSnapshot>>>) {
    let mut sampler = Some(Sampler::new());
    let mut last_key: Option<Vec<i64>> = None;
    loop {
        let server = *config.server.borrow_and_update();
        let locations = (config.disks)();
        let Some(mut current) = sampler.take() else {
            return;
        };
        let joined = tokio::task::spawn_blocking(move || {
            let snapshot = current.sample(server.pid, &locations);
            (current, snapshot)
        })
        .await;
        let Ok((returned, snapshot)) = joined else {
            tracing::warn!("resource sampling task failed; monitoring stopped");
            return;
        };
        sampler = Some(returned);
        let key = snapshot.display_key();
        if let Ok(mut guard) = latest.lock() {
            *guard = Some(snapshot.clone());
        }
        if last_key.as_ref() != Some(&key) {
            last_key = Some(key);
            (config.emit)(snapshot);
        }
        let wait = interval(server, (config.visible)());
        // A start or stop of the model is shown without waiting a full period.
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            changed = config.server.changed() => {
                if changed.is_err() {
                    tokio::time::sleep(wait).await;
                }
            }
        }
    }
}

struct Sampler {
    system: Option<System>,
    app_pid: Option<u32>,
    cpu_primed: bool,
    last_processes: Option<Instant>,
    disks: Option<Disks>,
    disks_read: Option<Instant>,
    nvml: Option<Nvml>,
    nvml_error: Option<(String, Instant)>,
}

impl Sampler {
    fn new() -> Self {
        Self {
            system: System::new().ok(),
            app_pid: sysinfo::get_current_pid().ok().map(Pid::as_u32),
            cpu_primed: false,
            last_processes: None,
            disks: None,
            disks_read: None,
            nvml: None,
            nvml_error: None,
        }
    }

    fn sample(
        &mut self,
        server_pid: Option<u32>,
        locations: &[(DiskRole, PathBuf)],
    ) -> ResourcesSnapshot {
        let (cpu_percent, memory, app, server) = self.read_system(server_pid);
        ResourcesSnapshot {
            version: SNAPSHOT_VERSION,
            taken_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
            cpu_percent,
            memory,
            gpu: self.read_gpu(),
            disks: self.read_disks(locations),
            app,
            server,
        }
    }

    fn read_system(
        &mut self,
        server_pid: Option<u32>,
    ) -> (
        Option<f32>,
        Option<MemoryMetrics>,
        Option<ProcessMetrics>,
        Option<ProcessMetrics>,
    ) {
        let Some(system) = self.system.as_mut() else {
            return (None, None, None, None);
        };
        system.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram().with_swap());
        system.refresh_cpu_usage();
        let cpu = self.cpu_primed.then(|| system.global_cpu_usage());
        self.cpu_primed = true;
        let memory = (system.total_memory() > 0).then(|| MemoryMetrics {
            total_bytes: system.total_memory(),
            available_bytes: system.available_memory(),
            commit_over_ram_bytes: system.used_swap(),
            commit_over_ram_limit_bytes: system.total_swap(),
        });

        let now = Instant::now();
        let elapsed = self
            .last_processes
            .map(|at| now.duration_since(at).as_secs_f64());
        self.last_processes = Some(now);
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_memory()
                .with_disk_usage(),
        );
        let Some(app_pid) = self.app_pid else {
            return (cpu, memory, None, None);
        };
        let parents: HashMap<u32, u32> = system
            .processes()
            .iter()
            .filter_map(|(pid, p)| p.parent().map(|parent| (pid.as_u32(), parent.as_u32())))
            .collect();
        let (app_tree, server_tree) = tree::split(&parents, app_pid, server_pid);
        let sum = |pids: &std::collections::HashSet<u32>| -> Option<ProcessMetrics> {
            let mut metrics = ProcessMetrics {
                process_count: 0,
                private_bytes: 0,
                working_set_bytes: 0,
                disk_read_bytes_per_sec: 0,
                disk_write_bytes_per_sec: 0,
            };
            let (mut read, mut written) = (0u64, 0u64);
            for pid in pids {
                let Some(process) = system.process(Pid::from_u32(*pid)) else {
                    continue;
                };
                metrics.process_count += 1;
                // Windows: virtual_memory() is PrivateUsage, memory() is the working set.
                metrics.private_bytes += process.virtual_memory();
                metrics.working_set_bytes += process.memory();
                let disk = process.disk_usage();
                read += disk.read_bytes;
                written += disk.written_bytes;
            }
            if let Some(seconds) = elapsed.filter(|s| *s > 0.0) {
                metrics.disk_read_bytes_per_sec = (read as f64 / seconds) as u64;
                metrics.disk_write_bytes_per_sec = (written as f64 / seconds) as u64;
            }
            (metrics.process_count > 0).then_some(metrics)
        };
        (cpu, memory, sum(&app_tree), sum(&server_tree))
    }

    fn read_gpu(&mut self) -> GpuMetrics {
        let mut metrics = GpuMetrics {
            unavailable_reason: None,
            name: None,
            vram_used_bytes: None,
            vram_total_bytes: None,
            util_percent: None,
            temperature_c: None,
        };
        if self.nvml.is_none() {
            let retry_due = self
                .nvml_error
                .as_ref()
                .is_none_or(|(_, at)| at.elapsed() >= NVML_RETRY);
            if retry_due {
                match Nvml::init() {
                    Ok(nvml) => {
                        self.nvml = Some(nvml);
                        self.nvml_error = None;
                    }
                    Err(error) => {
                        self.nvml_error = Some((format!("NVML: {error}"), Instant::now()));
                    }
                }
            }
        }
        let Some(nvml) = self.nvml.as_ref() else {
            metrics.unavailable_reason = self.nvml_error.as_ref().map(|(reason, _)| reason.clone());
            return metrics;
        };
        match nvml.device_by_index(0) {
            Ok(device) => {
                metrics.name = device.name().ok();
                match device.memory_info() {
                    Ok(info) => {
                        metrics.vram_used_bytes = Some(info.used);
                        metrics.vram_total_bytes = Some(info.total);
                    }
                    Err(error) => metrics.unavailable_reason = Some(format!("NVML: {error}")),
                }
                metrics.util_percent = device.utilization_rates().ok().map(|u| u.gpu);
                metrics.temperature_c = device.temperature(TemperatureSensor::Gpu).ok();
            }
            Err(error) => metrics.unavailable_reason = Some(format!("NVML: {error}")),
        }
        metrics
    }

    fn read_disks(&mut self, locations: &[(DiskRole, PathBuf)]) -> Vec<DiskSpace> {
        let stale = self
            .disks_read
            .is_none_or(|at| at.elapsed() >= DISKS_INTERVAL);
        if stale {
            self.disks =
                Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing().with_storage())
                    .ok();
            self.disks_read = Some(Instant::now());
        }
        let Some(disks) = self.disks.as_ref() else {
            return Vec::new();
        };
        let mounts: Vec<(String, u64, u64)> = disks
            .iter()
            .map(|d| {
                (
                    d.mount_point().to_string_lossy().into_owned(),
                    d.available_space(),
                    d.total_space(),
                )
            })
            .collect();
        let mut result: Vec<DiskSpace> = Vec::new();
        for (role, path) in locations {
            let Some((mount, available, total)) = mount_for(path, &mounts) else {
                continue;
            };
            // Data and model on one disk are shown once, as the data disk.
            if result.iter().any(|d| d.mount == *mount) {
                continue;
            }
            result.push(DiskSpace {
                role: *role,
                mount: mount.clone(),
                available_bytes: *available,
                total_bytes: *total,
            });
        }
        result
    }
}

/// The mount with the longest prefix of `path`. Windows paths compare
/// case-insensitively.
fn mount_for<'a>(path: &Path, mounts: &'a [(String, u64, u64)]) -> Option<&'a (String, u64, u64)> {
    let path = path.to_string_lossy().to_lowercase();
    mounts
        .iter()
        .filter(|(mount, _, _)| path.starts_with(&mount.to_lowercase()))
        .max_by_key(|(mount, _, _)| mount.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_follows_window_and_model_state() {
        let idle = ServerProcess::default();
        let loading = ServerProcess {
            pid: Some(5),
            starting: true,
        };
        assert_eq!(interval(idle, true), VISIBLE_INTERVAL);
        assert_eq!(interval(idle, false), HIDDEN_INTERVAL);
        assert_eq!(interval(loading, false), STARTING_INTERVAL);
    }

    #[test]
    fn mount_is_the_longest_case_insensitive_prefix() {
        let mounts = vec![
            ("C:\\".to_owned(), 1, 2),
            ("Z:\\".to_owned(), 3, 4),
            ("Z:\\LocalAI\\".to_owned(), 5, 6),
        ];
        let found = mount_for(Path::new("z:\\localai\\Bonsai-demo"), &mounts);
        assert_eq!(found.map(|m| m.1), Some(5));
        assert!(mount_for(Path::new("D:\\x"), &mounts).is_none());
    }

    #[test]
    fn a_sample_reports_this_process_and_no_foreign_server() {
        let mut sampler = Sampler::new();
        let first = sampler.sample(None, &[]);
        assert_eq!(first.version, SNAPSHOT_VERSION);
        assert!(first.cpu_percent.is_none(), "CPU needs two samples");
        let app = first.app.expect("own process is visible");
        assert!(app.process_count >= 1);
        assert!(app.working_set_bytes > 0);
        assert!(first.server.is_none());
        // PID 1 is not below our tree: it must not be reported as our server.
        let second = sampler.sample(Some(1), &[]);
        assert!(second.cpu_percent.is_some());
        assert!(second.server.is_none());
        // Without NVML (CI) the GPU is unavailable with a reason, not zeros.
        if second.gpu.vram_total_bytes.is_none() {
            assert!(second.gpu.unavailable_reason.is_some());
        }
    }
}
