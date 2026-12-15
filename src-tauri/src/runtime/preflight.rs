//! Checks run right before every managed start. Read-only: nothing here
//! changes the install, the system or other processes.

use std::collections::BTreeSet;

use serde::Serialize;

use super::http::{Health, LocalHttp};
use super::ports::{self, ProcessIdentity};

/// Warn below this much available RAM. The vision projector, the server
/// process and Windows itself need headroom even with all layers on GPU.
const MIN_AVAILABLE_RAM: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IssueCode {
    PortBusy,
    ExternalServer,
    ForeignLlamaServer,
    PortCheckFailed,
    LowRam,
    LowVram,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub code: IssueCode,
    pub message: String,
}

/// Memory as seen by the OS before start. VRAM is system-wide (NVML), not
/// what any particular model uses. `None` means not available, with a reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MemoryReport {
    pub ram_available_bytes: Option<u64>,
    pub ram_total_bytes: Option<u64>,
    pub vram_free_bytes: Option<u64>,
    pub vram_total_bytes: Option<u64>,
    pub vram_unavailable_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PreflightReport {
    pub blockers: Vec<Issue>,
    pub warnings: Vec<Issue>,
    pub memory: MemoryReport,
    /// Something answering `/health` already listens on the port.
    pub external_server_port: Option<u16>,
}

/// Port and process checks. `owned` is the identity of a still-running owned
/// leader, if any, so its tree is not reported as foreign.
pub async fn check_system(
    port: u16,
    owned: Option<ProcessIdentity>,
    http: &LocalHttp,
    report: &mut PreflightReport,
) {
    match tokio::task::spawn_blocking(move || ports::listeners_on(port)).await {
        Ok(Ok(listeners)) if listeners.is_empty() => {}
        Ok(Ok(listeners)) => {
            let who = listeners
                .iter()
                .map(|l| format!("{} (PID {})", l.name, l.pid))
                .collect::<Vec<_>>()
                .join(", ");
            // Only the public /health endpoint is probed; no key is ever
            // sent to a process the application did not start.
            if http.health(port).await == Health::Ready {
                report.external_server_port = Some(port);
                report.blockers.push(Issue {
                    code: IssueCode::ExternalServer,
                    message: format!("Порт {port} занят работающим сервером: {who}"),
                });
            } else {
                report.blockers.push(Issue {
                    code: IssueCode::PortBusy,
                    message: format!("Порт {port} занят: {who}"),
                });
            }
        }
        Ok(Err(error)) => report.blockers.push(Issue {
            code: IssueCode::PortCheckFailed,
            message: format!("Не удалось получить список занятых портов: {error}"),
        }),
        Err(error) => report.blockers.push(Issue {
            code: IssueCode::PortCheckFailed,
            message: format!("Проверка порта не выполнена: {error}"),
        }),
    }

    let foreign = tokio::task::spawn_blocking(move || {
        let system = ports::process_snapshot()?;
        let owned: BTreeSet<u32> = ports::owned_pids(&system, owned);
        Some(ports::foreign_llama_servers(&system, &owned))
    })
    .await
    .ok()
    .flatten();
    match foreign {
        Some(found) => {
            for server in found {
                report.blockers.push(Issue {
                    code: IssueCode::ForeignLlamaServer,
                    message: format!(
                        "Работает llama-server, запущенный не этим приложением: PID {} {}",
                        server.pid, server.path
                    ),
                });
            }
        }
        None => report.blockers.push(Issue {
            code: IssueCode::PortCheckFailed,
            message: "Не удалось получить список процессов".to_owned(),
        }),
    }
}

/// Memory snapshot plus warnings. `model_bytes` is a lower bound for what
/// all layers on GPU need, not an estimate of actual use.
pub async fn check_memory(model_bytes: u64, report: &mut PreflightReport) {
    let memory = tokio::task::spawn_blocking(read_memory)
        .await
        .unwrap_or_default();
    if let Some(available) = memory.ram_available_bytes
        && available < MIN_AVAILABLE_RAM
    {
        report.warnings.push(Issue {
            code: IssueCode::LowRam,
            message: format!(
                "Свободно только {} RAM (рекомендуется не меньше {})",
                gib(available),
                gib(MIN_AVAILABLE_RAM)
            ),
        });
    }
    if let Some(free) = memory.vram_free_bytes
        && free < model_bytes
    {
        report.warnings.push(Issue {
            code: IssueCode::LowVram,
            message: format!(
                "Свободной VRAM {} меньше размера файла модели {}",
                gib(free),
                gib(model_bytes)
            ),
        });
    }
    report.memory = memory;
}

fn read_memory() -> MemoryReport {
    let mut report = MemoryReport::default();
    if let Ok(mut system) = sysinfo::System::new() {
        system.refresh_memory();
        report.ram_available_bytes = Some(system.available_memory());
        report.ram_total_bytes = Some(system.total_memory());
    }
    match nvml_wrapper::Nvml::init().and_then(|nvml| {
        nvml.device_by_index(0)
            .and_then(|device| device.memory_info())
    }) {
        Ok(info) => {
            report.vram_free_bytes = Some(info.free);
            report.vram_total_bytes = Some(info.total);
        }
        Err(error) => report.vram_unavailable_reason = Some(format!("NVML: {error}")),
    }
    report
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn busy_port_without_http_server_blocks_start() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = socket.local_addr().expect("addr").port();
        let http = LocalHttp::new().expect("http");
        let mut report = PreflightReport::default();
        check_system(port, None, &http, &mut report).await;
        assert!(
            report
                .blockers
                .iter()
                .any(|i| i.code == IssueCode::PortBusy),
            "{report:?}"
        );
        assert_eq!(report.external_server_port, None);
    }

    #[tokio::test]
    async fn free_port_has_no_port_blocker() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("addr")
            .port();
        let http = LocalHttp::new().expect("http");
        let mut report = PreflightReport::default();
        check_system(port, None, &http, &mut report).await;
        assert!(
            !report
                .blockers
                .iter()
                .any(|i| matches!(i.code, IssueCode::PortBusy | IssueCode::ExternalServer)),
            "{report:?}"
        );
    }

    #[tokio::test]
    async fn memory_report_marks_missing_vram_with_reason() {
        let mut report = PreflightReport::default();
        check_memory(1, &mut report).await;
        assert!(report.memory.ram_total_bytes.is_some());
        assert!(
            report.memory.vram_free_bytes.is_some()
                || report.memory.vram_unavailable_reason.is_some()
        );
    }
}
