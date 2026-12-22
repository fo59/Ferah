//! Read-only security posture checks. Nothing is changed and nothing is
//! sent anywhere; results are only shown in the UI.

use serde::Serialize;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Check {
    pub id: &'static str,
    /// "ok", "warn" or "unknown".
    pub status: &'static str,
    pub value: Option<u32>,
}

fn check(id: &'static str, state: Option<bool>) -> Check {
    Check {
        id,
        status: match state {
            Some(true) => "ok",
            Some(false) => "warn",
            None => "unknown",
        },
        value: None,
    }
}

pub fn parse_filevault(s: &str) -> Option<bool> {
    if s.contains("FileVault is On") {
        Some(true)
    } else if s.contains("FileVault is Off") {
        Some(false)
    } else {
        None
    }
}

pub fn parse_firewall(s: &str) -> Option<bool> {
    let l = s.to_lowercase();
    if l.contains("state = 1") || l.contains("state = 2") || l.contains("is enabled") {
        Some(true)
    } else if l.contains("state = 0") || l.contains("is disabled") {
        Some(false)
    } else {
        None
    }
}

pub fn parse_sip(s: &str) -> Option<bool> {
    let l = s.to_lowercase();
    if l.contains("status: enabled") {
        Some(true)
    } else if l.contains("status: disabled") {
        Some(false)
    } else {
        None
    }
}

pub fn parse_gatekeeper(s: &str) -> Option<bool> {
    let l = s.to_lowercase();
    if l.contains("assessments enabled") {
        Some(true)
    } else if l.contains("assessments disabled") {
        Some(false)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn platform_checks() -> Vec<Check> {
    use crate::util::run;
    use std::time::Duration;
    let t = Duration::from_secs(4);
    vec![
        check(
            "disk_encryption",
            run("/usr/bin/fdesetup", &["status"], t)
                .as_deref()
                .and_then(parse_filevault),
        ),
        check(
            "firewall",
            run(
                "/usr/libexec/ApplicationFirewall/socketfilterfw",
                &["--getglobalstate"],
                t,
            )
            .as_deref()
            .and_then(parse_firewall),
        ),
        check(
            "sip",
            run("/usr/bin/csrutil", &["status"], t)
                .as_deref()
                .and_then(parse_sip),
        ),
        check(
            "gatekeeper",
            run("/usr/sbin/spctl", &["--status"], t)
                .as_deref()
                .and_then(parse_gatekeeper),
        ),
    ]
}

#[cfg(target_os = "linux")]
fn platform_checks() -> Vec<Check> {
    // dm-crypt (LUKS) devices have a "CRYPT-" uuid.
    let encrypted = std::fs::read_dir("/sys/block").ok().map(|entries| {
        entries.flatten().any(|e| {
            std::fs::read_to_string(e.path().join("dm/uuid")).is_ok_and(|u| u.starts_with("CRYPT-"))
        })
    });
    let secure_boot =
        std::fs::read("/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c")
            .ok()
            .and_then(|b| b.last().map(|v| *v == 1));
    let firewall = if std::fs::read_to_string("/etc/ufw/ufw.conf")
        .is_ok_and(|s| s.lines().any(|l| l.trim() == "ENABLED=yes"))
        || std::path::Path::new("/run/firewalld/firewalld.pid").exists()
        || std::path::Path::new("/var/run/firewalld.pid").exists()
    {
        Some(true)
    } else {
        None // nftables/iptables rules can't be read without root.
    };
    vec![
        check("disk_encryption", encrypted),
        check("firewall", firewall),
        check("secure_boot", secure_boot),
    ]
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform_checks() -> Vec<Check> {
    Vec::new()
}

pub fn run_checks() -> Vec<Check> {
    let mut checks = platform_checks();
    let exposed = crate::ports::list().iter().filter(|p| p.exposed).count() as u32;
    checks.push(Check {
        id: "exposed_ports",
        status: if exposed == 0 { "ok" } else { "warn" },
        value: Some(exposed),
    });
    checks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsers() {
        assert_eq!(parse_filevault("FileVault is On.\n"), Some(true));
        assert_eq!(parse_filevault("FileVault is Off.\n"), Some(false));
        assert_eq!(
            parse_firewall("Firewall is enabled. (State = 1)\n"),
            Some(true)
        );
        assert_eq!(
            parse_firewall("Firewall is disabled. (State = 0)\n"),
            Some(false)
        );
        assert_eq!(
            parse_sip("System Integrity Protection status: enabled.\n"),
            Some(true)
        );
        assert_eq!(
            parse_sip("System Integrity Protection status: disabled.\n"),
            Some(false)
        );
        assert_eq!(parse_gatekeeper("assessments enabled\n"), Some(true));
        assert_eq!(parse_gatekeeper("assessments disabled\n"), Some(false));
        assert_eq!(parse_gatekeeper("garbage"), None);
    }

    /// Runs the real checks but asserts only on shape; results are not printed.
    #[test]
    fn runs_without_output() {
        let checks = run_checks();
        assert!(checks.iter().any(|c| c.id == "exposed_ports"));
        assert!(checks
            .iter()
            .all(|c| matches!(c.status, "ok" | "warn" | "unknown")));
    }
}
