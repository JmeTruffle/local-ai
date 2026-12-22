//! Resource monitoring for the sidebar status block and the «Ресурсы» panel
//! (stage 4). Only the latest snapshot is kept; there is no history.
//!
//! Sources: `sysinfo` (CPU, RAM, commit beyond RAM, disks, process memory and
//! disk IO) and NVML (system-wide VRAM, GPU load, temperature). Metrics that
//! need PDH/WMI (pagefile use, shared GPU memory, private working set) are not
//! collected here: the UI labels them «нет данных».

pub mod monitor;
mod tree;

use serde::Serialize;

/// Bumped on incompatible changes of [`ResourcesSnapshot`].
pub const SNAPSHOT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcesSnapshot {
    pub version: u32,
    /// Milliseconds since the Unix epoch when the values were read.
    pub taken_at_ms: u64,
    /// Load of all logical CPUs, percent. `None` until two samples exist.
    pub cpu_percent: Option<f32>,
    pub memory: Option<MemoryMetrics>,
    pub gpu: GpuMetrics,
    pub disks: Vec<DiskSpace>,
    /// The application and its WebView2 processes, without the model server.
    pub app: Option<ProcessMetrics>,
    /// The managed model server. `None` when stopped or external: we do not
    /// read the memory of processes the application did not start.
    pub server: Option<ProcessMetrics>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryMetrics {
    pub total_bytes: u64,
    pub available_bytes: u64,
    /// Commit charge above physical RAM, i.e. what only the pagefile can back.
    /// Windows reports 0 while the commit charge fits in RAM.
    pub commit_over_ram_bytes: u64,
    /// Commit limit minus physical RAM (the pagefile part of the limit).
    pub commit_over_ram_limit_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuMetrics {
    /// Why the values are missing (NVML not available, no NVIDIA GPU, ...).
    pub unavailable_reason: Option<String>,
    pub name: Option<String>,
    pub vram_used_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
    pub util_percent: Option<u32>,
    pub temperature_c: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DiskRole {
    /// The disk of the application's `data` folder.
    Data,
    /// The disk of the selected model install.
    Model,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskSpace {
    pub role: DiskRole,
    /// Mount point as the OS reports it, e.g. `Z:\`.
    pub mount: String,
    pub available_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessMetrics {
    pub process_count: u32,
    /// Sum of private bytes (commit) of the tree.
    pub private_bytes: u64,
    /// Sum of working sets; includes pages shared between the processes.
    pub working_set_bytes: u64,
    pub disk_read_bytes_per_sec: u64,
    pub disk_write_bytes_per_sec: u64,
}

impl ResourcesSnapshot {
    /// What the UI shows, rounded: a new snapshot is emitted only when this
    /// changes (0.1 GB for memory, 1 % and 1 °C, 1 MB/s for disk activity).
    pub fn display_key(&self) -> Vec<i64> {
        let gb = |bytes: u64| (bytes / 100_000_000) as i64;
        let mbs = |bytes: u64| (bytes / 1_000_000) as i64;
        let opt = |value: Option<i64>| value.unwrap_or(-1);
        let mut key = vec![
            opt(self.cpu_percent.map(|v| v.round() as i64)),
            opt(self.memory.map(|m| gb(m.total_bytes))),
            opt(self.memory.map(|m| gb(m.available_bytes))),
            opt(self.memory.map(|m| gb(m.commit_over_ram_bytes))),
            opt(self.memory.map(|m| gb(m.commit_over_ram_limit_bytes))),
            i64::from(self.gpu.unavailable_reason.is_some()),
            opt(self.gpu.vram_used_bytes.map(gb)),
            opt(self.gpu.vram_total_bytes.map(gb)),
            opt(self.gpu.util_percent.map(i64::from)),
            opt(self.gpu.temperature_c.map(i64::from)),
        ];
        for disk in &self.disks {
            key.push(gb(disk.available_bytes));
            key.push(gb(disk.total_bytes));
        }
        for process in [self.app, self.server] {
            match process {
                Some(p) => key.extend([
                    i64::from(p.process_count),
                    gb(p.private_bytes),
                    gb(p.working_set_bytes),
                    mbs(p.disk_read_bytes_per_sec),
                    mbs(p.disk_write_bytes_per_sec),
                ]),
                None => key.push(-1),
            }
        }
        key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> ResourcesSnapshot {
        ResourcesSnapshot {
            version: SNAPSHOT_VERSION,
            taken_at_ms: 1,
            cpu_percent: Some(12.4),
            memory: Some(MemoryMetrics {
                total_bytes: 16_000_000_000,
                available_bytes: 8_000_000_000,
                commit_over_ram_bytes: 0,
                commit_over_ram_limit_bytes: 48_000_000_000,
            }),
            gpu: GpuMetrics {
                unavailable_reason: None,
                name: Some("GPU".into()),
                vram_used_bytes: Some(7_000_000_000),
                vram_total_bytes: Some(8_000_000_000),
                util_percent: Some(40),
                temperature_c: Some(55),
            },
            disks: vec![],
            app: Some(ProcessMetrics {
                process_count: 5,
                private_bytes: 150_000_000,
                working_set_bytes: 300_000_000,
                disk_read_bytes_per_sec: 0,
                disk_write_bytes_per_sec: 0,
            }),
            server: None,
        }
    }

    #[test]
    fn small_changes_do_not_change_the_display_key() {
        let a = snapshot();
        let mut b = a.clone();
        b.taken_at_ms = 99;
        b.cpu_percent = Some(12.2);
        if let Some(m) = b.memory.as_mut() {
            m.available_bytes += 10_000_000;
        }
        assert_eq!(a.display_key(), b.display_key());
    }

    #[test]
    fn visible_changes_change_the_display_key() {
        let a = snapshot();
        let mut b = a.clone();
        b.gpu.vram_used_bytes = Some(7_200_000_000);
        assert_ne!(a.display_key(), b.display_key());
        let mut c = a.clone();
        c.server = Some(ProcessMetrics {
            process_count: 1,
            private_bytes: 1,
            working_set_bytes: 1,
            disk_read_bytes_per_sec: 0,
            disk_write_bytes_per_sec: 0,
        });
        assert_ne!(a.display_key(), c.display_key());
    }

    /// The DTO against the shared JSON contract (`src/shared/ipc/contract.fixture.json`).
    #[test]
    fn snapshot_matches_contract() {
        let mut sample = snapshot();
        // Exact in f32, so the JSON number is the same.
        sample.cpu_percent = Some(12.5);
        sample.disks = vec![DiskSpace {
            role: DiskRole::Model,
            mount: "Z:\\".into(),
            available_bytes: 120_000_000_000,
            total_bytes: 500_000_000_000,
        }];
        let all: serde_json::Value = serde_json::from_str(include_str!(
            "../../../src/shared/ipc/contract.fixture.json"
        ))
        .expect("fixture json");
        assert_eq!(
            serde_json::to_value(sample).expect("serialize"),
            all["resourcesSnapshot"]
        );
    }
}
