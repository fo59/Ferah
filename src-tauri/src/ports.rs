//! Lists TCP ports that the user's own processes are listening on.
//! Read-only; nothing is sent anywhere. Stopping a listener goes through
//! the same verified path as every other stop (`killer`).

use crate::killer;
use serde::Serialize;
use std::collections::BTreeMap;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const MAX_PORTS: usize = 200;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PortInfo {
    pub port: u16,
    /// Listening address as shown by the OS ("127.0.0.1", "*", "::1", ...).
    pub addr: String,
    /// Reachable from other machines (not bound to loopback only).
    pub exposed: bool,
    pub pid: u32,
    pub start: u64,
    pub name: String,
    pub killable: bool,
}

/// Raw (pid, address, port) listeners before process metadata is attached.
type Raw = Vec<(u32, String, u16)>;

pub fn is_loopback(addr: &str) -> bool {
    let a = addr.trim_matches(|c| c == '[' || c == ']');
    a == "localhost"
        || a.starts_with("127.")
        || a == "::1"
        || a == "0:0:0:0:0:0:0:1"
        || a.starts_with("::ffff:127.")
}

#[cfg(target_os = "macos")]
fn raw_listeners() -> Raw {
    use std::time::Duration;
    // lsof ships with macOS and, without root, only reports our own processes.
    let Some(out) = crate::util::run(
        "/usr/sbin/lsof",
        &["-nP", "-iTCP", "-sTCP:LISTEN", "-Fpcn", "+c", "0"],
        Duration::from_secs(4),
    ) else {
        return Vec::new();
    };
    parse_lsof(&out)
}

/// Parses `lsof -F pcn` output.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_lsof(out: &str) -> Raw {
    let mut res = Vec::new();
    let mut pid: Option<u32> = None;
    for line in out.lines() {
        // Split on the first *character*, never a byte index: names can be
        // non-ASCII and slicing mid-character would abort the app.
        let mut chars = line.chars();
        let tag = chars.next();
        let val = chars.as_str();
        match tag {
            Some('p') => pid = val.parse().ok(),
            Some('n') => {
                let Some(pid) = pid else { continue };
                // "*:3000", "127.0.0.1:5432", "[::1]:8080"
                let Some((addr, port)) = val.rsplit_once(':') else {
                    continue;
                };
                let Ok(port) = port.parse::<u16>() else {
                    continue;
                };
                res.push((
                    pid,
                    addr.trim_matches(|c| c == '[' || c == ']').to_string(),
                    port,
                ));
            }
            _ => {}
        }
    }
    res
}

#[cfg(target_os = "linux")]
fn raw_listeners() -> Raw {
    use std::collections::HashMap;
    let mut by_inode: HashMap<u64, (String, u16)> = HashMap::new();
    for (file, v6) in [("/proc/net/tcp", false), ("/proc/net/tcp6", true)] {
        if let Ok(s) = std::fs::read_to_string(file) {
            for (inode, addr, port) in parse_proc_net_tcp(&s, v6) {
                by_inode.insert(inode, (addr, port));
            }
        }
    }
    if by_inode.is_empty() {
        return Vec::new();
    }
    // Map socket inodes to our own processes (other users' fds are unreadable anyway).
    let mut res = Vec::new();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return res;
    };
    for p in procs.flatten() {
        let Some(pid) = p.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(fds) = std::fs::read_dir(p.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(target) = std::fs::read_link(fd.path()) else {
                continue;
            };
            let t = target.to_string_lossy();
            if let Some(inode) = t
                .strip_prefix("socket:[")
                .and_then(|r| r.strip_suffix(']'))
                .and_then(|n| n.parse::<u64>().ok())
            {
                if let Some((addr, port)) = by_inode.get(&inode) {
                    res.push((pid, addr.clone(), *port));
                }
            }
        }
    }
    res
}

/// Parses /proc/net/tcp{,6}; returns (inode, address, port) for LISTEN sockets.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn parse_proc_net_tcp(s: &str, v6: bool) -> Vec<(u64, String, u16)> {
    let mut out = Vec::new();
    for line in s.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 10 || cols[3] != "0A" {
            continue;
        }
        let Some((hex_addr, hex_port)) = cols[1].split_once(':') else {
            continue;
        };
        let Ok(port) = u16::from_str_radix(hex_port, 16) else {
            continue;
        };
        let Ok(inode) = cols[9].parse::<u64>() else {
            continue;
        };
        let Some(addr) = decode_addr(hex_addr, v6) else {
            continue;
        };
        out.push((inode, addr, port));
    }
    out
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn decode_addr(hex: &str, v6: bool) -> Option<String> {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| {
            hex.get(i..i + 2)
                .and_then(|b| u8::from_str_radix(b, 16).ok())
        })
        .collect::<Option<_>>()?;
    // The kernel prints each 32-bit word in host (little-endian) order.
    let mut fixed = Vec::with_capacity(bytes.len());
    for word in bytes.chunks(4) {
        fixed.extend(word.iter().rev());
    }
    if !v6 && fixed.len() == 4 {
        let ip = std::net::Ipv4Addr::new(fixed[0], fixed[1], fixed[2], fixed[3]);
        return Some(if ip.is_unspecified() {
            "*".into()
        } else {
            ip.to_string()
        });
    }
    if v6 && fixed.len() == 16 {
        let arr: [u8; 16] = fixed.try_into().ok()?;
        let ip = std::net::Ipv6Addr::from(arr);
        if ip.is_unspecified() {
            return Some("*".into());
        }
        if let Some(v4) = ip.to_ipv4_mapped() {
            return Some(v4.to_string());
        }
        return Some(ip.to_string());
    }
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn raw_listeners() -> Raw {
    Vec::new()
}

pub fn list() -> Vec<PortInfo> {
    let raw = raw_listeners();
    let pids: Vec<Pid> = raw.iter().map(|(p, _, _)| Pid::from_u32(*p)).collect();
    let Ok(mut sys) = System::new() else {
        return Vec::new();
    };
    sys.refresh_processes_specifics(
        ProcessesToUpdate::Some(&pids),
        true,
        ProcessRefreshKind::nothing()
            .with_user(UpdateKind::OnlyIfNotSet)
            .with_exe(UpdateKind::OnlyIfNotSet),
    );
    let uid = crate::platform::current_uid();
    let own = std::process::id();

    // One row per (pid, port); a socket bound on both IPv4 and IPv6 counts once.
    let mut map: BTreeMap<(u16, u32), PortInfo> = BTreeMap::new();
    for (pid, addr, port) in raw {
        let Some(p) = sys.process(Pid::from_u32(pid)) else {
            continue;
        };
        let exposed = !is_loopback(&addr);
        let entry = map.entry((port, pid)).or_insert_with(|| PortInfo {
            port,
            addr: addr.clone(),
            exposed,
            pid,
            start: p.start_time(),
            name: p.name().to_string_lossy().into_owned(),
            killable: killer::verify(&sys, pid, p.start_time(), uid, own).is_ok(),
        });
        if exposed && !entry.exposed {
            entry.exposed = true;
            entry.addr = addr;
        }
    }
    map.into_values().take(MAX_PORTS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lsof_non_ascii() {
        // Regression: a line starting with a multi-byte character used to panic.
        assert!(parse_lsof("日本\np1\nn*:1\n").len() == 1);
        assert!(parse_lsof("é").is_empty());
    }

    #[test]
    fn parses_lsof() {
        let out =
            "p100\ncnode\nf23\nn*:3000\nf24\nn[::1]:3001\np200\ncpostgres\nf5\nn127.0.0.1:5432\n";
        assert_eq!(
            parse_lsof(out),
            vec![
                (100, "*".into(), 3000),
                (100, "::1".into(), 3001),
                (200, "127.0.0.1".into(), 5432)
            ]
        );
    }

    #[test]
    fn parses_proc_net_tcp() {
        let v4 = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0 100 0 0 10 0\n   1: 00000000:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 12346 1 0 100 0 0 10 0\n   2: 0100007F:1F91 0100007F:9999 01 00000000:00000000 00:00000000 00000000  1000        0 12347 1 0 100 0 0 10 0\n";
        assert_eq!(
            parse_proc_net_tcp(v4, false),
            vec![(12345, "127.0.0.1".into(), 8080), (12346, "*".into(), 3000)]
        );
        let v6 = "header\n   0: 00000000000000000000000001000000:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 999 1 0\n";
        assert_eq!(
            parse_proc_net_tcp(v6, true),
            vec![(999, "::1".into(), 8080)]
        );
    }

    #[test]
    fn loopback() {
        assert!(is_loopback("127.0.0.1"));
        assert!(is_loopback("::1"));
        assert!(is_loopback("[::1]"));
        assert!(!is_loopback("*"));
        assert!(!is_loopback("0.0.0.0"));
        assert!(!is_loopback("192.168.1.20"));
    }

    /// Opens a listener of our own and checks that it is found. Only our own
    /// entry is inspected; nothing about other ports is printed.
    #[test]
    fn finds_own_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let me = std::process::id();
        let found = list().into_iter().find(|p| p.pid == me && p.port == port);
        let p = found.expect("own listener not found");
        assert!(!p.exposed);
        // A process can never stop itself through Ferah.
        assert!(!p.killable);
    }
}
