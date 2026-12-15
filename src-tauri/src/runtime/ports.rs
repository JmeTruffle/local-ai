//! Who listens on a TCP port, and whether that process belongs to the tree
//! the application started. Ownership is decided by PID ancestry plus start
//! times (to defeat PID reuse), never by process name or HTTP answers.

use std::collections::BTreeSet;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

/// Identity of a process the application started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    /// Seconds since the epoch as reported by the OS.
    pub start_time: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listener {
    pub pid: u32,
    pub name: String,
}

/// PIDs of every process with a TCP socket in LISTEN state on `port`, on
/// any local address: a listener on 0.0.0.0 or :: conflicts as well.
pub fn listeners_on(port: u16) -> Result<Vec<Listener>, String> {
    let all = listeners::get_all().map_err(|error| error.to_string())?;
    let mut found: Vec<Listener> = all
        .into_iter()
        .filter(|l| {
            l.protocol == listeners::Protocol::TCP
                && l.state == listeners::SocketState::Listen
                && l.socket.port() == port
        })
        .map(|l| Listener {
            pid: l.process.pid,
            name: l.process.name,
        })
        .collect();
    found.sort_by_key(|l| l.pid);
    found.dedup_by_key(|l| l.pid);
    Ok(found)
}

pub fn process_snapshot() -> Option<System> {
    let mut system = System::new().ok()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
    );
    Some(system)
}

/// Reads the start time of a freshly spawned process.
pub fn identify(pid: u32) -> Option<ProcessIdentity> {
    let mut system = System::new().ok()?;
    let target = [Pid::from_u32(pid)];
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&target),
        true,
        ProcessRefreshKind::nothing(),
    );
    let process = system.process(Pid::from_u32(pid))?;
    Some(ProcessIdentity {
        pid,
        start_time: process.start_time(),
    })
}

/// True if `pid` is the leader or one of its descendants. Each step up the
/// parent chain must not predate the leader, so a stale parent PID that was
/// reused by our leader is not mistaken for ownership.
pub fn is_owned(system: &System, pid: u32, leader: ProcessIdentity) -> bool {
    let mut current = Pid::from_u32(pid);
    for _ in 0..64 {
        let Some(process) = system.process(current) else {
            return false;
        };
        if process.start_time() < leader.start_time {
            return false;
        }
        if current.as_u32() == leader.pid {
            return process.start_time() == leader.start_time;
        }
        match process.parent() {
            Some(parent) if parent != current => current = parent,
            _ => return false,
        }
    }
    false
}

/// All PIDs in the owned tree, for excluding them from foreign-process checks.
pub fn owned_pids(system: &System, leader: Option<ProcessIdentity>) -> BTreeSet<u32> {
    let Some(leader) = leader else {
        return BTreeSet::new();
    };
    system
        .processes()
        .keys()
        .map(|pid| pid.as_u32())
        .filter(|pid| is_owned(system, *pid, leader))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignServer {
    pub pid: u32,
    pub path: String,
}

/// `llama-server` processes the application did not start (matched by the
/// executable file name, falling back to the process name).
pub fn foreign_llama_servers(system: &System, owned: &BTreeSet<u32>) -> Vec<ForeignServer> {
    let mut found: Vec<ForeignServer> = system
        .processes()
        .iter()
        .filter(|(pid, _)| !owned.contains(&pid.as_u32()))
        .filter(|(_, process)| {
            let name = process
                .exe()
                .and_then(|exe| exe.file_name())
                .unwrap_or_else(|| process.name());
            let name = name.to_string_lossy().to_ascii_lowercase();
            name == "llama-server.exe" || name == "llama-server"
        })
        .map(|(pid, process)| ForeignServer {
            pid: pid.as_u32(),
            path: process
                .exe()
                .map(|exe| exe.display().to_string())
                .unwrap_or_default(),
        })
        .collect();
    found.sort_by_key(|f| f.pid);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_own_listener_and_its_owner() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = socket.local_addr().expect("addr").port();
        let found = listeners_on(port).expect("listeners");
        assert_eq!(
            found.iter().map(|l| l.pid).collect::<Vec<_>>(),
            vec![std::process::id()]
        );
        drop(socket);
        assert!(listeners_on(port).expect("listeners").is_empty());
    }

    #[test]
    fn ownership_requires_matching_start_time() {
        let me = identify(std::process::id()).expect("identify self");
        let system = process_snapshot().expect("snapshot");
        assert!(is_owned(&system, me.pid, me));
        let reused = ProcessIdentity {
            pid: me.pid,
            start_time: me.start_time + 1,
        };
        assert!(!is_owned(&system, me.pid, reused));
        // Our parent predates us, so it is never part of our tree.
        if let Some(parent) = system
            .process(Pid::from_u32(me.pid))
            .and_then(|p| p.parent())
        {
            assert!(!is_owned(&system, parent.as_u32(), me));
        }
    }
}
