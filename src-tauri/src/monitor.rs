//! Collects system metrics. Designed to be cheap: expensive sources
//! (process table, sensors, disks) are refreshed less often or only while
//! the UI is visible.

use crate::categories::{self, Category};
use crate::platform::{self, Pressure};
use serde::Serialize;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use sysinfo::{
    Components, CpuRefreshKind, Disks, Gpus, MemoryRefreshKind, Networks, Pid, ProcessRefreshKind,
    ProcessesToUpdate, RefreshKind, System, UpdateKind,
};

const COMPONENTS_EVERY: Duration = Duration::from_secs(3);
const DISKS_EVERY: Duration = Duration::from_secs(30);
const PROCS_PER_GROUP: usize = 12;
const MAX_SYSTEM_GROUPS: usize = 40;

#[derive(Serialize, Clone)]
pub struct Snapshot {
    pub cpu: CpuInfo,
    pub memory: MemInfo,
    pub network: NetInfo,
    pub temps: TempInfo,
    pub gpu: Option<GpuInfo>,
    pub disk: Option<DiskInfo>,
    pub system: SysInfo,
    pub own: OwnUsage,
    /// Only present when the process table was refreshed (UI visible).
    pub groups: Option<Vec<ProcGroup>>,
    pub health: Health,
}

#[derive(Serialize, Clone)]
pub struct CpuInfo {
    pub usage: f32,
    pub cores: Vec<f32>,
    pub load: [f64; 3],
    pub brand: String,
}

#[derive(Serialize, Clone)]
pub struct MemInfo {
    pub total: u64,
    pub used: u64,
    pub app: u64,
    pub wired: u64,
    pub compressed: u64,
    pub cached: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub pressure: &'static str,
}

#[derive(Serialize, Clone)]
pub struct NetInfo {
    pub rx_rate: u64,
    pub tx_rate: u64,
    pub rx_total: u64,
    pub tx_total: u64,
}

#[derive(Serialize, Clone)]
pub struct Sensor {
    pub label: String,
    pub temp: f32,
}

#[derive(Serialize, Clone, Default)]
pub struct TempInfo {
    /// Hottest CPU die sensor (what matters for throttling).
    pub cpu: Option<f32>,
    pub max: Option<f32>,
    /// OS thermal state (macOS): nominal / fair / serious / critical.
    pub thermal: Option<&'static str>,
    /// Temperatures at which this CPU family starts to be worth a warning.
    pub warn_at: f32,
    pub critical_at: f32,
    pub sensors: Vec<Sensor>,
}

#[derive(Serialize, Clone)]
pub struct GpuInfo {
    pub name: String,
    pub usage: Option<f32>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
}

#[derive(Serialize, Clone)]
pub struct DiskInfo {
    pub total: u64,
    pub available: u64,
}

#[derive(Serialize, Clone)]
pub struct SysInfo {
    pub host: String,
    pub os: String,
    pub uptime: u64,
    pub process_count: usize,
}

#[derive(Serialize, Clone, Default)]
pub struct OwnUsage {
    pub cpu: f32,
    pub memory: u64,
}

#[derive(Serialize, Clone)]
pub struct ProcItem {
    pub pid: u32,
    pub start: u64,
    pub name: String,
    pub cpu: f32,
    pub memory: u64,
}

#[derive(Serialize, Clone)]
pub struct ProcGroup {
    pub key: String,
    pub name: String,
    pub category: Category,
    pub cpu: f32,
    pub memory: u64,
    pub count: usize,
    pub killable: bool,
    pub ollama: bool,
    /// Every (pid, start_time) pair of the group: start_time guards
    /// against acting on a recycled PID.
    pub targets: Vec<(u32, u64)>,
    /// Heaviest processes, for the expanded view.
    pub procs: Vec<ProcItem>,
}

#[derive(Serialize, Clone)]
pub struct Issue {
    pub code: &'static str,
    pub level: &'static str,
    pub value: Option<f64>,
    pub name: Option<String>,
    pub key: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct Health {
    pub level: &'static str,
    pub issues: Vec<Issue>,
}

pub struct Monitor {
    sys: System,
    networks: Option<Networks>,
    components: Option<Components>,
    disks: Option<Disks>,
    gpus: Option<Gpus>,
    last_net: Instant,
    last_components: Option<Instant>,
    last_disks: Option<Instant>,
    temps: TempInfo,
    disk: Option<DiskInfo>,
    self_pid: Pid,
    uid: u32,
    host: String,
    os: String,
    brand: String,
    last_groups: Vec<ProcGroup>,
}

impl Monitor {
    pub fn new() -> Result<Self, String> {
        let sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing().with_usage())
                .with_memory(MemoryRefreshKind::everything()),
        )
        .map_err(|e| e.to_string())?;
        let brand = sys
            .cpus()
            .first()
            .map(|c| c.brand().trim().to_string())
            .unwrap_or_default();
        Ok(Self {
            sys,
            networks: Networks::new_with_refreshed_list().ok(),
            components: Components::new_with_refreshed_list().ok(),
            disks: Disks::new_with_refreshed_list().ok(),
            gpus: Gpus::new_with_refreshed_list().ok(),
            last_net: Instant::now(),
            last_components: None,
            last_disks: None,
            temps: TempInfo::default(),
            disk: None,
            self_pid: sysinfo::get_current_pid().unwrap_or(Pid::from_u32(0)),
            uid: platform::current_uid(),
            host: System::host_name().unwrap_or_default(),
            os: System::long_os_version().unwrap_or_default(),
            brand,
            last_groups: Vec::new(),
        })
    }

    pub fn groups(&self) -> &[ProcGroup] {
        &self.last_groups
    }

    pub fn refresh(&mut self, with_processes: bool) -> Snapshot {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();

        // Network rates.
        let elapsed = self.last_net.elapsed().as_secs_f64().max(0.05);
        self.last_net = Instant::now();
        let (mut rx, mut tx, mut rx_total, mut tx_total) = (0u64, 0u64, 0u64, 0u64);
        if let Some(n) = self.networks.as_mut() {
            n.refresh(true);
        }
        for (name, data) in self.networks.iter().flat_map(|n| n.iter()) {
            let name = name.to_string_lossy();
            if name.starts_with("lo")
                || name.starts_with("utun")
                || name.starts_with("awdl")
                || name.starts_with("llw")
            {
                continue;
            }
            rx += data.received();
            tx += data.transmitted();
            rx_total += data.total_received();
            tx_total += data.total_transmitted();
        }

        if self
            .last_components
            .is_none_or(|t| t.elapsed() >= COMPONENTS_EVERY)
        {
            if let Some(c) = self.components.as_mut() {
                c.refresh(true);
                self.temps = read_temps(c);
            }
            self.last_components = Some(Instant::now());
        }
        if self.last_disks.is_none_or(|t| t.elapsed() >= DISKS_EVERY) {
            if let Some(d) = self.disks.as_mut() {
                d.refresh(true);
                self.disk = root_disk(d);
            }
            self.last_disks = Some(Instant::now());
        }

        let gpu = self.gpus.as_mut().and_then(|g| {
            g.refresh(true);
            g.iter()
                .max_by(|a, b| {
                    a.usage()
                        .unwrap_or(0.0)
                        .total_cmp(&b.usage().unwrap_or(0.0))
                })
                .map(|g| GpuInfo {
                    name: g.model().unwrap_or("GPU").to_string(),
                    usage: g.usage(),
                    memory_used: g.used_memory(),
                    memory_total: g.total_memory(),
                })
        });

        let groups = if with_processes {
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing()
                    .with_cpu()
                    .with_memory()
                    .with_exe(UpdateKind::OnlyIfNotSet)
                    .with_cmd(UpdateKind::OnlyIfNotSet)
                    .with_user(UpdateKind::OnlyIfNotSet),
            );
            self.last_groups = self.build_groups();
            Some(self.last_groups.clone())
        } else {
            self.sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[self.self_pid]),
                false,
                ProcessRefreshKind::nothing().with_cpu().with_memory(),
            );
            None
        };

        let own = self
            .sys
            .process(self.self_pid)
            .map(|p| OwnUsage {
                cpu: p.cpu_usage(),
                memory: p.memory(),
            })
            .unwrap_or_default();

        let total = self.sys.total_memory();
        let breakdown = platform::mem_breakdown();
        let used = match breakdown {
            #[cfg(target_os = "macos")]
            Some(b) => (b.app + b.wired + b.compressed).min(total),
            _ => self.sys.used_memory(),
        };
        let b = breakdown.unwrap_or_default();
        let pressure = platform::pressure().unwrap_or_else(|| {
            let avail = self.sys.available_memory() as f64 / total.max(1) as f64;
            if avail < 0.07 {
                Pressure::Critical
            } else if avail < 0.15 {
                Pressure::Warn
            } else {
                Pressure::Normal
            }
        });

        let load = System::load_average()
            .map(|l| [l.one, l.five, l.fifteen])
            .unwrap_or([0.0; 3]);
        let memory = MemInfo {
            total,
            used,
            app: b.app,
            wired: b.wired,
            compressed: b.compressed,
            cached: b.cached,
            swap_total: self.sys.total_swap(),
            swap_used: self.sys.used_swap(),
            pressure: pressure.as_str(),
        };
        let cpu = CpuInfo {
            usage: self.sys.global_cpu_usage(),
            cores: self.sys.cpus().iter().map(|c| c.usage()).collect(),
            load,
            brand: self.brand.clone(),
        };
        let health = assess(&cpu, &memory, &self.temps, &self.last_groups);

        Snapshot {
            cpu,
            memory,
            network: NetInfo {
                rx_rate: (rx as f64 / elapsed) as u64,
                tx_rate: (tx as f64 / elapsed) as u64,
                rx_total,
                tx_total,
            },
            temps: self.temps.clone(),
            gpu,
            disk: self.disk.clone(),
            system: SysInfo {
                host: self.host.clone(),
                os: self.os.clone(),
                uptime: System::uptime().unwrap_or(0),
                process_count: self.sys.processes().len(),
            },
            own,
            groups,
            health,
        }
    }

    fn build_groups(&self) -> Vec<ProcGroup> {
        let mut map: HashMap<String, ProcGroup> = HashMap::new();
        for (pid, p) in self.sys.processes() {
            // Skip threads (Linux tasks) and kernel threads.
            if p.thread_kind().is_some() {
                continue;
            }
            let name = p.name().to_string_lossy();
            if name.is_empty() {
                continue;
            }
            let (key, label) = categories::group_identity(&name, p.exe(), p.cmd());
            let lower_name = name.to_lowercase();
            let is_own_user = p.user_id().is_some_and(|u| **u == self.uid)
                && !categories::is_os_component(p.exe(), &name.to_lowercase());
            let killable = is_own_user
                && *pid != self.self_pid
                && pid.as_u32() > 1
                && !categories::is_protected(&lower_name);

            let entry = map.entry(key.clone()).or_insert_with(|| {
                let lower_label = label.to_lowercase();
                let cmd_lower = categories::is_interpreter(&lower_name).then(|| {
                    p.cmd()
                        .iter()
                        .take(24)
                        .map(|s| s.to_string_lossy().to_lowercase())
                        .collect::<Vec<_>>()
                        .join(" ")
                });
                let category = if !is_own_user {
                    Category::System
                } else {
                    categories::classify(&lower_label, &lower_name, cmd_lower.as_deref())
                };
                ProcGroup {
                    ollama: categories::word_match(&lower_label, "ollama"),
                    key,
                    name: label,
                    category,
                    cpu: 0.0,
                    memory: 0,
                    count: 0,
                    killable: true,
                    targets: Vec::new(),
                    procs: Vec::new(),
                }
            });
            entry.cpu += p.cpu_usage();
            entry.memory += p.memory();
            entry.count += 1;
            // A group is only killable if every member is.
            entry.killable &= killable;
            if !is_own_user {
                entry.category = Category::System;
            }
            entry.targets.push((pid.as_u32(), p.start_time()));
            entry.procs.push(ProcItem {
                pid: pid.as_u32(),
                start: p.start_time(),
                name: name.into_owned(),
                cpu: p.cpu_usage(),
                memory: p.memory(),
            });
        }
        let mut groups: Vec<ProcGroup> = map.into_values().collect();
        for g in &mut groups {
            g.procs.sort_by_key(|p| std::cmp::Reverse(p.memory));
            if g.killable {
                g.procs.truncate(PROCS_PER_GROUP);
            } else {
                // Nothing can be done with these: keep the payload small.
                g.procs.truncate(3);
                g.targets.clear();
            }
        }
        groups.sort_by_key(|g| std::cmp::Reverse(g.memory));
        // Keep every actionable group, plus the heaviest system ones.
        let mut system_kept = 0;
        groups.retain(|g| {
            if g.killable {
                true
            } else {
                system_kept += 1;
                system_kept <= MAX_SYSTEM_GROUPS
            }
        });
        groups
    }
}

/// Apple Silicon is designed to run hot: 90-100 °C on the die under
/// sustained load is normal and it throttles itself around ~105 °C.
/// x86 parts (Intel/AMD) typically have Tjmax around 95-105 °C.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
const TEMP_LIMITS: (f32, f32) = (98.0, 106.0);
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
const TEMP_LIMITS: (f32, f32) = (88.0, 96.0);

fn read_temps(components: &Components) -> TempInfo {
    let mut sensors: Vec<Sensor> = components
        .iter()
        .filter_map(|c| {
            let t = c.temperature()?;
            (t.is_finite() && t > 0.0 && t < 150.0).then(|| Sensor {
                label: c.label().to_string(),
                temp: t,
            })
        })
        .collect();
    sensors.sort_by(|a, b| b.temp.total_cmp(&a.temp));
    let max = sensors.first().map(|s| s.temp);
    // Prefer explicit die/package sensors, then per-core ones.
    let pick = |pred: &dyn Fn(&str) -> bool| -> Option<f32> {
        sensors
            .iter()
            .filter(|s| pred(&s.label.to_lowercase()))
            .map(|s| s.temp)
            .reduce(f32::max)
    };
    let cpu = pick(&|l| {
        l.contains("tdie")
            || l.contains("tctl")
            || l.contains("package id")
            || l.contains("cpu die")
    })
    .or_else(|| {
        pick(&|l| {
            l.contains("core")
                || l.contains("cpu")
                || l.contains("k10temp")
                || l.contains("coretemp")
        })
    })
    .or(max);
    sensors.truncate(24);
    TempInfo {
        cpu,
        max,
        thermal: platform::thermal_state(),
        warn_at: TEMP_LIMITS.0,
        critical_at: TEMP_LIMITS.1,
        sensors,
    }
}

fn root_disk(disks: &Disks) -> Option<DiskInfo> {
    // On macOS the data volume is the one that fills up.
    let pick = disks
        .iter()
        .find(|d| d.mount_point() == std::path::Path::new("/System/Volumes/Data"))
        .or_else(|| {
            disks
                .iter()
                .find(|d| d.mount_point() == std::path::Path::new("/"))
        })?;
    Some(DiskInfo {
        total: pick.total_space(),
        available: pick.available_space(),
    })
}

const GB: u64 = 1024 * 1024 * 1024;

fn assess(cpu: &CpuInfo, mem: &MemInfo, temps: &TempInfo, groups: &[ProcGroup]) -> Health {
    let mut issues = Vec::new();
    let issue = |code, level, value: Option<f64>| Issue {
        code,
        level,
        value,
        name: None,
        key: None,
    };
    match mem.pressure {
        "critical" => issues.push(issue("mem_pressure", "critical", None)),
        "warn" => issues.push(issue("mem_pressure", "warn", None)),
        _ => {}
    }
    match temps.thermal {
        Some("critical") => issues.push(issue("throttling", "critical", None)),
        Some("serious") => issues.push(issue("throttling", "warn", None)),
        _ => {}
    }
    if let Some(t) = temps.cpu {
        if t >= temps.critical_at {
            issues.push(issue("hot", "critical", Some(t as f64)));
        } else if t >= temps.warn_at {
            issues.push(issue("hot", "warn", Some(t as f64)));
        }
    }
    if cpu.usage >= 90.0 {
        issues.push(issue("cpu_high", "warn", Some(cpu.usage as f64)));
    }
    if mem.swap_total > 0 && mem.swap_used > 4 * GB {
        issues.push(issue("swap_high", "warn", Some(mem.swap_used as f64)));
    }
    let disk_heavy_threshold = (mem.total / 8).max(GB);
    for g in groups
        .iter()
        .filter(|g| {
            g.killable
                && matches!(
                    g.category,
                    Category::Ai | Category::Container | Category::Simulator
                )
                && g.memory >= disk_heavy_threshold
        })
        .take(3)
    {
        issues.push(Issue {
            code: "heavy_group",
            level: "info",
            value: Some(g.memory as f64),
            name: Some(g.name.clone()),
            key: Some(g.key.clone()),
        });
    }
    let level = if issues.iter().any(|i| i.level == "critical") {
        "critical"
    } else if issues.iter().any(|i| i.level == "warn") {
        "warn"
    } else {
        "good"
    };
    Health { level, issues }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Smoke test against the real machine. Prints only aggregate numbers,
    /// never process names or command lines.
    #[test]
    #[ignore]
    fn smoke() {
        let mut m = Monitor::new().unwrap();
        m.refresh(true);
        std::thread::sleep(Duration::from_millis(600));
        let t0 = Instant::now();
        let s = m.refresh(true);
        let with_procs = t0.elapsed();
        let t1 = Instant::now();
        m.refresh(false);
        let light = t1.elapsed();
        let groups = s.groups.unwrap();
        let mut cats: HashMap<String, usize> = HashMap::new();
        for g in &groups {
            *cats.entry(format!("{:?}", g.category)).or_default() += 1;
        }
        println!(
            "cpu={:.1}% cores={} mem={:.1}/{:.1}GB pressure={} temp={:?} thermal={:?} gpu={:?} disk={} rx={} groups={} procs={} cats={:?} health={} own_mem={:.1}MB refresh_full={:?} refresh_light={:?}",
            s.cpu.usage, s.cpu.cores.len(),
            s.memory.used as f64 / 1e9, s.memory.total as f64 / 1e9, s.memory.pressure,
            s.temps.cpu, s.temps.thermal, s.gpu.map(|g| g.usage), s.disk.is_some(), s.network.rx_rate,
            groups.len(), s.system.process_count, cats, s.health.level,
            s.own.memory as f64 / 1e6, with_procs, light
        );
        assert!(s.memory.total > 0);
    }
}

#[cfg(test)]
mod sensor_probe {
    /// Lists hardware sensor labels (no personal data) to tune heuristics.
    #[test]
    #[ignore]
    fn sensors() {
        let c = sysinfo::Components::new_with_refreshed_list().unwrap();
        for s in c.iter() {
            println!(
                "{:<28} {:?} max={:?} crit={:?}",
                s.label(),
                s.temperature(),
                s.max(),
                s.critical()
            );
        }
    }
}
