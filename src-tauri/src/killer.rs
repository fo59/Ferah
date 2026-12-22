//! Terminating processes, safely.
//!
//! Rules enforced here (never trust the UI):
//! * only processes owned by the current user,
//! * never PID 0/1, never this app, never protected system/shell processes,
//! * the (pid, start_time) pair must still match, so a recycled PID is
//!   never signalled,
//! * graceful SIGTERM first; SIGKILL only after a grace period and only if
//!   the very same process is still alive.
//!
//! No privilege escalation is ever attempted.

use crate::categories;
use crate::platform;
use serde::Serialize;
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const GRACE: Duration = Duration::from_secs(3);
pub const MAX_TARGETS: usize = 512;

#[derive(Serialize, Default, Debug)]
pub struct KillReport {
    pub signalled: usize,
    pub refused: usize,
    pub gone: usize,
}

pub fn verify(sys: &System, pid: u32, start: u64, uid: u32, own: u32) -> Result<(), &'static str> {
    if pid <= 1 || pid == own {
        return Err("refused");
    }
    let p = sys.process(Pid::from_u32(pid)).ok_or("gone")?;
    if p.start_time() != start {
        return Err("gone");
    }
    if !p.user_id().is_some_and(|u| **u == uid) {
        return Err("refused");
    }
    let name = p.name().to_string_lossy().to_lowercase();
    if categories::is_protected(&name) || categories::is_os_component(p.exe(), &name) {
        return Err("refused");
    }
    Ok(())
}

fn refresh(sys: &mut System, pids: &[Pid]) {
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(pids),
        true,
        ProcessRefreshKind::nothing()
            .with_user(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet),
    );
}

/// Sends SIGTERM to every verified target and, if `escalate`, SIGKILL to
/// the ones that are still the same process after the grace period.
pub fn terminate(targets: Vec<(u32, u64)>, escalate: bool) -> KillReport {
    let mut targets = targets;
    targets.truncate(MAX_TARGETS);
    targets.sort_unstable();
    targets.dedup();

    let uid = platform::current_uid();
    let own = std::process::id();
    let pids: Vec<Pid> = targets.iter().map(|(p, _)| Pid::from_u32(*p)).collect();
    let mut report = KillReport::default();
    let Ok(mut sys) = System::new() else {
        report.refused = targets.len();
        return report;
    };
    refresh(&mut sys, &pids);

    let mut signalled = Vec::new();
    for &(pid, start) in &targets {
        match verify(&sys, pid, start, uid, own) {
            Ok(()) => {
                if send_signal(pid, start, libc::SIGTERM) {
                    report.signalled += 1;
                    signalled.push((pid, start));
                } else {
                    report.gone += 1;
                }
            }
            Err("gone") => report.gone += 1,
            Err(_) => report.refused += 1,
        }
    }

    if escalate && !signalled.is_empty() {
        std::thread::spawn(move || {
            std::thread::sleep(GRACE);
            let pids: Vec<Pid> = signalled.iter().map(|(p, _)| Pid::from_u32(*p)).collect();
            let Ok(mut sys) = System::new() else { return };
            refresh(&mut sys, &pids);
            for (pid, start) in signalled {
                if verify(&sys, pid, start, uid, own).is_ok() {
                    send_signal(pid, start, libc::SIGKILL);
                }
            }
        });
    }
    report
}

/// On Linux a pidfd is opened first and the start time re-checked through
/// it, which makes the signal race-free against PID reuse.
#[cfg(target_os = "linux")]
fn send_signal(pid: u32, start: u64, sig: i32) -> bool {
    // SAFETY: plain syscalls with integer arguments; the fd is closed below.
    unsafe {
        let fd = libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) as i32;
        if fd < 0 {
            // Old kernel: fall back to kill(2) (start time was verified just before).
            return libc::kill(pid as libc::pid_t, sig) == 0;
        }
        let Ok(mut sys) = System::new() else {
            libc::close(fd);
            return false;
        };
        sys.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[Pid::from_u32(pid)]),
            true,
            ProcessRefreshKind::nothing(),
        );
        let same = sys
            .process(Pid::from_u32(pid))
            .is_some_and(|p| p.start_time() == start);
        let ok = same
            && libc::syscall(
                libc::SYS_pidfd_send_signal,
                fd,
                sig,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            ) == 0;
        libc::close(fd);
        ok
    }
}

#[cfg(not(target_os = "linux"))]
fn send_signal(pid: u32, _start: u64, sig: i32) -> bool {
    // SAFETY: kill(2) with a verified, positive pid (never 0 or -1, which
    // would broadcast to a process group).
    pid > 1 && unsafe { libc::kill(pid as libc::pid_t, sig) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_self_init_and_bogus() {
        let own = std::process::id();
        let r = terminate(vec![(0, 0), (1, 0), (own, 0)], false);
        assert_eq!(r.signalled, 0);
        // A random non-existent pid with a fake start time is "gone".
        let r = terminate(vec![(4_000_000, 123)], false);
        assert_eq!(r.signalled, 0);
    }

    #[test]
    fn refuses_stale_start_time() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id();
        // Wrong start time: must not be signalled.
        let r = terminate(vec![(pid, 1)], false);
        assert_eq!(r.signalled, 0);
        // Correct start time: terminated.
        let mut sys = System::new().unwrap();
        refresh(&mut sys, &[Pid::from_u32(pid)]);
        let start = sys.process(Pid::from_u32(pid)).unwrap().start_time();
        let r = terminate(vec![(pid, start)], false);
        assert_eq!(r.signalled, 1);
        let _ = child.wait();
    }
}
