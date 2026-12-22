//! Battery and power draw (laptops). Read-only.

use serde::Serialize;

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Battery {
    pub percent: f32,
    pub charging: bool,
    pub plugged: bool,
    /// Current discharge (or charge) power in watts.
    pub watts: Option<f32>,
    /// Remaining capacity relative to design capacity.
    pub health: Option<f32>,
    pub cycles: Option<u32>,
    pub minutes_left: Option<u32>,
}

/// Parses `ioreg -rn AppleSmartBattery` text output.
pub fn parse_ioreg(s: &str) -> Option<Battery> {
    let get = |key: &str| -> Option<&str> {
        let needle = format!("\"{key}\" = ");
        s.lines()
            .find_map(|l| l.trim_start_matches([' ', '\t', '|']).strip_prefix(&needle))
            .map(|v| v.trim())
    };
    let num = |key: &str| get(key).and_then(|v| v.parse::<u64>().ok());
    let yes = |key: &str| get(key).map(|v| v == "Yes");

    let max = num("MaxCapacity")?;
    let cur = num("CurrentCapacity")?;
    if max == 0 {
        return None;
    }
    let percent = (cur as f32 / max as f32 * 100.0).clamp(0.0, 100.0);
    // Amperage is a signed value printed as unsigned.
    let amps = num("InstantAmperage")
        .or_else(|| num("Amperage"))
        .map(|a| a as i64);
    let volts = num("Voltage");
    let watts = match (amps, volts) {
        (Some(a), Some(v)) if a != 0 => {
            Some((a.unsigned_abs() as f32 * v as f32 / 1_000_000.0).min(500.0))
        }
        _ => None,
    };
    let design = num("DesignCapacity");
    let raw_max = num("AppleRawMaxCapacity").or(if max > 100 { Some(max) } else { None });
    let health = match (raw_max, design) {
        (Some(r), Some(d)) if d > 0 => Some((r as f32 / d as f32 * 100.0).min(100.0)),
        _ => None,
    };
    let minutes_left = num("TimeRemaining")
        .filter(|m| *m > 0 && *m < 6000)
        .map(|m| m as u32);
    Some(Battery {
        percent,
        charging: yes("IsCharging").unwrap_or(false),
        plugged: yes("ExternalConnected").unwrap_or(false),
        watts,
        health,
        cycles: num("CycleCount").map(|c| c as u32),
        minutes_left,
    })
}

#[cfg(target_os = "macos")]
pub fn read() -> Option<Battery> {
    let out = crate::util::run(
        "/usr/sbin/ioreg",
        &["-rn", "AppleSmartBattery"],
        std::time::Duration::from_secs(3),
    )?;
    parse_ioreg(&out)
}

#[cfg(target_os = "linux")]
pub fn read() -> Option<Battery> {
    let dir = std::fs::read_dir("/sys/class/power_supply")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Battery"))?;
    let rd = |f: &str| {
        std::fs::read_to_string(dir.join(f))
            .ok()
            .map(|s| s.trim().to_string())
    };
    let n = |f: &str| rd(f).and_then(|s| s.parse::<f64>().ok());
    let status = rd("status").unwrap_or_default();
    let watts = n("power_now")
        .map(|p| p / 1e6)
        .or_else(|| Some(n("current_now")? * n("voltage_now")? / 1e12))
        .filter(|w| *w > 0.0)
        .map(|w| w as f32);
    let full = n("energy_full").or_else(|| n("charge_full"));
    let design = n("energy_full_design").or_else(|| n("charge_full_design"));
    Some(Battery {
        percent: n("capacity")? as f32,
        charging: status == "Charging",
        plugged: status != "Discharging",
        watts,
        health: match (full, design) {
            (Some(f), Some(d)) if d > 0.0 => Some((f / d * 100.0).min(100.0) as f32),
            _ => None,
        },
        cycles: n("cycle_count").filter(|c| *c > 0.0).map(|c| c as u32),
        minutes_left: None,
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn read() -> Option<Battery> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_apple_silicon_ioreg() {
        let s = r#"
    | |   "AppleRawMaxCapacity" = 4300
    | |   "CurrentCapacity" = 76
    | |   "MaxCapacity" = 100
    | |   "IsCharging" = No
    | |   "ExternalConnected" = No
    | |   "InstantAmperage" = 18446744073709550616
    | |   "Voltage" = 12000
    | |   "DesignCapacity" = 4790
    | |   "CycleCount" = 87
    | |   "TimeRemaining" = 312
"#;
        let b = parse_ioreg(s).unwrap();
        assert_eq!(b.percent, 76.0);
        assert!(!b.charging && !b.plugged);
        // -1000 mA * 12 V = 12 W
        assert!((b.watts.unwrap() - 12.0).abs() < 0.01);
        assert!((b.health.unwrap() - 89.77).abs() < 0.1);
        assert_eq!(b.cycles, Some(87));
        assert_eq!(b.minutes_left, Some(312));
    }

    #[test]
    fn no_battery() {
        assert!(parse_ioreg("").is_none());
    }
}
