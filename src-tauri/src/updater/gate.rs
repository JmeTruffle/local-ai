//! `MaintenanceGate` (ADR 0002, section 5): the single point where starting a
//! model (button, autostart), connecting an external server and, later,
//! generation and agent runs meet the update installation. Both sides take
//! the same mutex, so a start cannot slip in between the installer's check
//! of the runtime and the installation itself.

use std::sync::{Arc, Mutex, MutexGuard};

use crate::error::{ErrorCode, IpcError};

#[derive(Debug, Default)]
struct Inner {
    maintenance: bool,
    active: usize,
}

#[derive(Debug, Default)]
pub struct MaintenanceGate {
    inner: Mutex<Inner>,
}

/// Held while a task runs; dropping it ends the task.
#[derive(Debug)]
#[must_use = "the task ends when the pass is dropped"]
pub struct TaskPass {
    gate: Arc<MaintenanceGate>,
}

/// Held by the installer. Dropping it leaves maintenance mode, which is what
/// every reversible failure wants; [`Maintenance::keep_until_exit`] keeps the
/// mode once irreversible steps have run.
#[derive(Debug)]
#[must_use = "maintenance ends when this is dropped"]
pub struct Maintenance {
    gate: Arc<MaintenanceGate>,
}

/// Why maintenance mode was not entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Tasks hold passes; their number.
    ActiveTasks(usize),
    /// Another installation already holds maintenance mode.
    AlreadyInMaintenance,
}

impl MaintenanceGate {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // The counters stay consistent even if a holder panicked.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn begin_task(self: &Arc<Self>) -> Result<TaskPass, IpcError> {
        let mut inner = self.lock();
        if inner.maintenance {
            return Err(IpcError::new(
                ErrorCode::UpdateInProgress,
                "Идёт установка обновления; действие недоступно",
            ));
        }
        inner.active += 1;
        Ok(TaskPass {
            gate: Arc::clone(self),
        })
    }

    /// Atomically forbids new passes. With tasks still running, or with
    /// maintenance already held by someone else, the mode is not entered.
    pub fn enter_maintenance(self: &Arc<Self>) -> Result<Maintenance, Refusal> {
        let mut inner = self.lock();
        if inner.maintenance {
            return Err(Refusal::AlreadyInMaintenance);
        }
        if inner.active > 0 {
            return Err(Refusal::ActiveTasks(inner.active));
        }
        inner.maintenance = true;
        Ok(Maintenance {
            gate: Arc::clone(self),
        })
    }

    pub fn active_tasks(&self) -> usize {
        self.lock().active
    }
}

impl Drop for TaskPass {
    fn drop(&mut self) {
        let mut inner = self.gate.lock();
        inner.active = inner.active.saturating_sub(1);
    }
}

impl Maintenance {
    /// After the runtime is shut down and the database closed there is no way
    /// back without a restart, so new tasks stay refused.
    pub fn keep_until_exit(self) {
        std::mem::forget(self);
    }
}

impl Drop for Maintenance {
    fn drop(&mut self) {
        self.gate.lock().maintenance = false;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::*;

    #[test]
    fn tasks_block_maintenance_and_maintenance_blocks_tasks() {
        let gate = MaintenanceGate::new();
        let pass = gate.begin_task().expect("pass");
        assert_eq!(
            gate.enter_maintenance().expect_err("busy"),
            Refusal::ActiveTasks(1)
        );
        drop(pass);
        let maintenance = gate.enter_maintenance().expect("maintenance");
        let error = gate.begin_task().expect_err("blocked");
        assert_eq!(error.code, ErrorCode::UpdateInProgress);
        drop(maintenance);
        let _pass = gate.begin_task().expect("open again");
    }

    #[test]
    fn kept_maintenance_never_ends() {
        let gate = MaintenanceGate::new();
        gate.enter_maintenance()
            .expect("maintenance")
            .keep_until_exit();
        assert!(gate.begin_task().is_err());
    }

    #[test]
    fn maintenance_cannot_be_entered_twice() {
        let gate = MaintenanceGate::new();
        let first = gate.enter_maintenance().expect("first");
        assert_eq!(
            gate.enter_maintenance().expect_err("second"),
            Refusal::AlreadyInMaintenance
        );
        // The second refusal must not end the first holder's mode.
        assert!(gate.begin_task().is_err());
        drop(first);
        let _again = gate.enter_maintenance().expect("free again");
    }

    /// Several installations racing: exactly one holds maintenance.
    #[test]
    fn concurrent_installations_have_one_winner() {
        for _ in 0..100 {
            let gate = MaintenanceGate::new();
            let barrier = Arc::new(Barrier::new(4));
            let handles: Vec<_> = (0..4)
                .map(|_| {
                    let (g, b) = (Arc::clone(&gate), Arc::clone(&barrier));
                    std::thread::spawn(move || {
                        b.wait();
                        g.enter_maintenance().ok()
                    })
                })
                .collect();
            let winners: Vec<_> = handles
                .into_iter()
                .filter_map(|h| h.join().expect("join"))
                .collect();
            assert_eq!(winners.len(), 1);
        }
    }

    /// A start and an installation racing: exactly one side wins each round,
    /// never both and never neither.
    #[test]
    fn concurrent_start_and_install_have_one_winner() {
        for _ in 0..200 {
            let gate = MaintenanceGate::new();
            let barrier = Arc::new(Barrier::new(2));
            let (g, b) = (Arc::clone(&gate), Arc::clone(&barrier));
            let starter = std::thread::spawn(move || {
                b.wait();
                g.begin_task().ok()
            });
            barrier.wait();
            let maintenance = gate.enter_maintenance().ok();
            let pass = starter.join().expect("join");
            assert!(
                pass.is_some() != maintenance.is_some(),
                "exactly one winner"
            );
        }
    }
}
