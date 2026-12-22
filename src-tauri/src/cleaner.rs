//! Finds reclaimable disk space and leftover background services.
//!
//! Safety rules:
//! * only fixed, well-known locations inside the user's home are looked at;
//!   file *contents* are never read (only names, sizes and launch configs),
//! * nothing happens without an explicit click, and items are moved to the
//!   Trash (recoverable), never deleted,
//! * the UI only sends an item id; paths are resolved and re-validated here
//!   (inside home, not home itself, not a symlink, from the last scan),
//! * caches whose tool is currently running are refused,
//! * no root, no system locations.

use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const WALK_MAX_ENTRIES: usize = 2_000_000;
const WALK_MAX_TIME: Duration = Duration::from_secs(20);

#[derive(Serialize, Clone, Debug)]
pub struct RelatedPath {
    pub display: String,
    pub size: u64,
    #[serde(skip)]
    pub path: PathBuf,
}

#[derive(Serialize, Clone, Debug)]
pub struct Item {
    pub id: String,
    /// "cache" or "service".
    pub kind: &'static str,
    pub name: String,
    /// Path with the home directory shown as "~".
    pub display: String,
    pub size: u64,
    /// Name of a running tool that uses this cache (cleaning is refused).
    pub busy: Option<String>,
    /// For services: "app_removed" or "missing_program".
    pub reason: Option<&'static str>,
    pub related: Vec<RelatedPath>,
    #[serde(skip)]
    pub path: PathBuf,
    #[serde(skip)]
    pub service_label: Option<String>,
}

struct CacheDef {
    id: &'static str,
    name: &'static str,
    rel: &'static str,
    busy: &'static [&'static str],
}

#[cfg(target_os = "macos")]
const CACHES: &[CacheDef] = &[
    CacheDef {
        id: "xcode-derived",
        name: "Xcode DerivedData",
        rel: "Library/Developer/Xcode/DerivedData",
        busy: &["xcode", "xcodebuild"],
    },
    CacheDef {
        id: "xcode-device-support",
        name: "Xcode iOS DeviceSupport",
        rel: "Library/Developer/Xcode/iOS DeviceSupport",
        busy: &["xcode"],
    },
    CacheDef {
        id: "simulator-caches",
        name: "Simulator caches",
        rel: "Library/Developer/CoreSimulator/Caches",
        busy: &["simulator"],
    },
    CacheDef {
        id: "npm",
        name: "npm cache",
        rel: ".npm/_cacache",
        busy: &["npm"],
    },
    CacheDef {
        id: "pnpm",
        name: "pnpm store",
        rel: "Library/pnpm/store",
        busy: &["pnpm"],
    },
    CacheDef {
        id: "yarn",
        name: "Yarn cache",
        rel: "Library/Caches/Yarn",
        busy: &["yarn"],
    },
    CacheDef {
        id: "bun",
        name: "Bun cache",
        rel: ".bun/install/cache",
        busy: &["bun"],
    },
    CacheDef {
        id: "pip",
        name: "pip cache",
        rel: "Library/Caches/pip",
        busy: &["pip", "pip3"],
    },
    CacheDef {
        id: "uv",
        name: "uv cache",
        rel: ".cache/uv",
        busy: &["uv"],
    },
    CacheDef {
        id: "cargo-registry",
        name: "Cargo registry cache",
        rel: ".cargo/registry/cache",
        busy: &["cargo", "rustc"],
    },
    CacheDef {
        id: "cargo-git",
        name: "Cargo git checkouts",
        rel: ".cargo/git/checkouts",
        busy: &["cargo", "rustc"],
    },
    CacheDef {
        id: "go-build",
        name: "Go build cache",
        rel: "Library/Caches/go-build",
        busy: &["go"],
    },
    CacheDef {
        id: "gradle",
        name: "Gradle caches",
        rel: ".gradle/caches",
        busy: &["gradle"],
    },
    CacheDef {
        id: "homebrew",
        name: "Homebrew downloads",
        rel: "Library/Caches/Homebrew",
        busy: &["brew"],
    },
    CacheDef {
        id: "playwright",
        name: "Playwright browsers",
        rel: "Library/Caches/ms-playwright",
        busy: &[],
    },
    CacheDef {
        id: "cocoapods",
        name: "CocoaPods cache",
        rel: "Library/Caches/CocoaPods",
        busy: &["pod"],
    },
];

#[cfg(not(target_os = "macos"))]
const CACHES: &[CacheDef] = &[
    CacheDef {
        id: "npm",
        name: "npm cache",
        rel: ".npm/_cacache",
        busy: &["npm"],
    },
    CacheDef {
        id: "pnpm",
        name: "pnpm store",
        rel: ".local/share/pnpm/store",
        busy: &["pnpm"],
    },
    CacheDef {
        id: "yarn",
        name: "Yarn cache",
        rel: ".cache/yarn",
        busy: &["yarn"],
    },
    CacheDef {
        id: "bun",
        name: "Bun cache",
        rel: ".bun/install/cache",
        busy: &["bun"],
    },
    CacheDef {
        id: "pip",
        name: "pip cache",
        rel: ".cache/pip",
        busy: &["pip", "pip3"],
    },
    CacheDef {
        id: "uv",
        name: "uv cache",
        rel: ".cache/uv",
        busy: &["uv"],
    },
    CacheDef {
        id: "cargo-registry",
        name: "Cargo registry cache",
        rel: ".cargo/registry/cache",
        busy: &["cargo", "rustc"],
    },
    CacheDef {
        id: "cargo-git",
        name: "Cargo git checkouts",
        rel: ".cargo/git/checkouts",
        busy: &["cargo", "rustc"],
    },
    CacheDef {
        id: "go-build",
        name: "Go build cache",
        rel: ".cache/go-build",
        busy: &["go"],
    },
    CacheDef {
        id: "gradle",
        name: "Gradle caches",
        rel: ".gradle/caches",
        busy: &["gradle"],
    },
    CacheDef {
        id: "homebrew",
        name: "Homebrew downloads",
        rel: ".cache/Homebrew",
        busy: &["brew"],
    },
    CacheDef {
        id: "playwright",
        name: "Playwright browsers",
        rel: ".cache/ms-playwright",
        busy: &[],
    },
];

pub fn display_path(home: &Path, p: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Disk usage of a directory tree. Never follows symlinks; bounded in
/// entries and time so a huge tree can't stall the app.
pub fn dir_size(root: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let start = Instant::now();
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            seen += 1;
            if seen > WALK_MAX_ENTRIES || start.elapsed() > WALK_MAX_TIME {
                return total;
            }
            let Ok(meta) = e.path().symlink_metadata() else {
                continue;
            };
            total += meta.blocks() * 512;
            if meta.is_dir() {
                stack.push(e.path());
            }
        }
    }
    total
}

fn path_size(p: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    match p.symlink_metadata() {
        Ok(m) if m.is_dir() => dir_size(p),
        Ok(m) => m.blocks() * 512,
        Err(_) => 0,
    }
}

fn scan_caches(home: &Path, running: &HashSet<String>) -> Vec<Item> {
    let mut out = Vec::new();
    for def in CACHES {
        let path = home.join(def.rel);
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let size = dir_size(&path);
        if size < 1024 * 1024 {
            continue;
        }
        out.push(Item {
            id: format!("cache:{}", def.id),
            kind: "cache",
            name: def.name.to_string(),
            display: display_path(home, &path),
            size,
            busy: def
                .busy
                .iter()
                .find(|b| running.contains(**b))
                .map(|b| b.to_string()),
            reason: None,
            related: Vec::new(),
            path,
            service_label: None,
        });
    }
    out.sort_by_key(|i| std::cmp::Reverse(i.size));
    out
}

fn is_safe_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 200
        && label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-@".contains(c))
        && !label.starts_with('-')
}

// ------------------------------------------------------------------ macOS

/// First two reverse-DNS components: "com.figma.agent" -> "com.figma".
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn vendor_of(label: &str) -> Option<String> {
    let mut parts = label.split('.');
    let a = parts.next()?;
    let b = parts.next()?;
    (!a.is_empty() && !b.is_empty() && parts.next().is_some())
        .then(|| format!("{a}.{b}").to_lowercase())
}

/// Reads `Label` and the program path from a launchd plist. Binary plists
/// are converted with Apple's own `plutil` (absolute path, timeout).
#[cfg(target_os = "macos")]
fn read_launch_plist(path: &Path) -> Option<(String, Option<String>)> {
    let p = path.to_str()?;
    let json = crate::util::run(
        "/usr/bin/plutil",
        &["-convert", "json", "-o", "-", "--", p],
        Duration::from_secs(3),
    )?;
    let v: serde_json::Value = serde_json::from_str(&json).ok()?;
    let label = v.get("Label")?.as_str()?.to_string();
    let program = v
        .get("Program")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("ProgramArguments")?.as_array()?.first()?.as_str())
        .map(|s| s.to_string());
    Some((label, program))
}

#[cfg(target_os = "macos")]
fn bundle_id(app: &Path) -> Option<String> {
    let plist = app.join("Contents/Info.plist");
    let p = plist.to_str()?;
    let out = crate::util::run(
        "/usr/bin/plutil",
        &["-extract", "CFBundleIdentifier", "raw", "-o", "-", "--", p],
        Duration::from_secs(2),
    )?;
    let id = out.trim().to_lowercase();
    (!id.is_empty()).then_some(id)
}

/// Bundle ids (and "name:<app>" entries) of installed apps (two levels deep, to include folders like
/// /Applications/Utilities or /Applications/Setapp).
#[cfg(target_os = "macos")]
fn installed_bundle_ids(app_dirs: &[PathBuf]) -> HashSet<String> {
    let mut ids = HashSet::new();
    let visit = |dir: &Path, depth: u8, ids: &mut HashSet<String>| -> Vec<PathBuf> {
        let mut sub = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten().take(2000) {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "app") {
                    if let Some(id) = bundle_id(&p) {
                        ids.insert(id);
                    }
                    // App names too: an agent's vendor id does not always
                    // match its app's (com.dropbox.* vs com.getdropbox.*).
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        ids.insert(format!("name:{}", stem.to_lowercase()));
                    }
                } else if depth == 0 && p.is_dir() {
                    sub.push(p);
                }
            }
        }
        sub
    };
    for d in app_dirs {
        for sub in visit(d, 0, &mut ids) {
            visit(&sub, 1, &mut ids);
        }
    }
    ids
}

/// Decides whether a launch agent is a leftover. Pure function for testing.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn classify_agent(
    home: &Path,
    label: &str,
    program: Option<&str>,
    installed: &HashSet<String>,
) -> Option<&'static str> {
    let lower = label.to_lowercase();
    if lower.starts_with("com.apple.") {
        return None;
    }
    let program = program?;
    let prog = Path::new(program);
    // Programs on external drives may just be unmounted: never flag those.
    if prog.starts_with("/Volumes") || prog.starts_with("/Network") {
        return None;
    }
    if prog.is_absolute() && prog.symlink_metadata().is_err() {
        return Some("missing_program");
    }
    // Only helpers living inside ~/Library are attributed to an app; tools
    // installed elsewhere (Homebrew, /usr/local, ...) are never flagged.
    if !prog.starts_with(home.join("Library")) {
        return None;
    }
    let vendor = vendor_of(&lower)?;
    let prefix = format!("{vendor}.");
    let vendor_installed = installed
        .iter()
        .any(|id| id == &vendor || id.starts_with(&prefix));
    if vendor_installed {
        return None;
    }
    // Second line of defence against false positives: if any word of the
    // label, or the Application Support folder the helper lives in, matches
    // the name of an installed app, assume that app still owns it.
    const GENERIC: &[&str] = &[
        "com", "org", "net", "io", "app", "apps", "agent", "helper", "update", "updater",
        "launcher", "service", "daemon", "plist", "login", "menu", "mac", "macos", "desktop",
        "client", "sync",
    ];
    let mut words: Vec<String> = lower
        .split(['.', '-', '_'])
        .filter(|w| w.len() >= 3 && !GENERIC.contains(w))
        .map(|w| w.to_string())
        .collect();
    if let Ok(rest) = prog.strip_prefix(home.join("Library/Application Support")) {
        if let Some(first) = rest.components().next() {
            words.push(first.as_os_str().to_string_lossy().to_lowercase());
        }
    }
    let app_names: Vec<&str> = installed
        .iter()
        .filter_map(|i| i.strip_prefix("name:"))
        .collect();
    let owned = words.iter().any(|w| {
        app_names.iter().any(|n| {
            let n_compact = n.replace(' ', "");
            n == w
                || n_compact == *w
                || (w.len() >= 4
                    && (n_compact.contains(w.as_str())
                        || w.contains(n_compact.as_str()) && n_compact.len() >= 4))
        })
    });
    (!owned).then_some("app_removed")
}

/// Files an uninstalled app left in ~/Library, matched by the agent's
/// vendor prefix and by the folder its helper lives in.
#[cfg(target_os = "macos")]
fn related_paths(home: &Path, vendor: &str, program: &Path) -> Vec<RelatedPath> {
    let mut out: Vec<PathBuf> = Vec::new();
    let support = home.join("Library/Application Support");
    if let Ok(rest) = program.strip_prefix(&support) {
        if let Some(first) = rest.components().next() {
            out.push(support.join(first));
        }
    }
    for (dir, ext) in [
        ("Library/Caches", None),
        ("Library/Preferences", Some("plist")),
        ("Library/HTTPStorages", None),
        ("Library/Saved Application State", None),
    ] {
        let Ok(entries) = std::fs::read_dir(home.join(dir)) else {
            continue;
        };
        for e in entries.flatten().take(5000) {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with(&format!("{vendor}."))
                && ext.is_none_or(|x| name.ends_with(x) || !name.contains('.'))
            {
                out.push(e.path());
            }
        }
    }
    out.sort();
    out.dedup();
    out.into_iter()
        .filter(|p| {
            p.symlink_metadata()
                .is_ok_and(|m| !m.file_type().is_symlink())
        })
        .map(|p| RelatedPath {
            display: display_path(home, &p),
            size: path_size(&p),
            path: p,
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn scan_services(home: &Path, app_dirs: &[PathBuf]) -> Vec<Item> {
    let agents = home.join("Library/LaunchAgents");
    let Ok(entries) = std::fs::read_dir(&agents) else {
        return Vec::new();
    };
    let installed = installed_bundle_ids(app_dirs);
    let mut out = Vec::new();
    for e in entries.flatten().take(500) {
        let path = e.path();
        if path.extension().is_none_or(|x| x != "plist") {
            continue;
        }
        if path
            .symlink_metadata()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(true)
        {
            continue;
        }
        let Some((label, program)) = read_launch_plist(&path) else {
            continue;
        };
        if !is_safe_label(&label) {
            continue;
        }
        let Some(reason) = classify_agent(home, &label, program.as_deref(), &installed) else {
            continue;
        };
        let related = match (reason, vendor_of(&label), program.as_deref()) {
            ("app_removed", Some(vendor), Some(prog)) => {
                related_paths(home, &vendor, Path::new(prog))
            }
            _ => Vec::new(),
        };
        let size = path_size(&path) + related.iter().map(|r| r.size).sum::<u64>();
        out.push(Item {
            id: format!("service:{label}"),
            kind: "service",
            name: label.clone(),
            display: display_path(home, &path),
            size,
            busy: None,
            reason: Some(reason),
            related,
            path,
            service_label: Some(label),
        });
    }
    out
}

// ------------------------------------------------------------------ Linux

/// First token of an Exec=/ExecStart= line, without systemd prefixes.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn exec_program(line: &str) -> Option<String> {
    let tok = line.split_whitespace().next()?;
    let tok = tok
        .trim_start_matches(['-', '@', '+', '!', ':'])
        .trim_matches('"');
    (!tok.is_empty()).then(|| tok.to_string())
}

#[cfg(not(target_os = "macos"))]
fn program_exists(prog: &str, home: &Path) -> bool {
    if prog.starts_with('/') {
        return Path::new(prog).exists();
    }
    let dirs = [
        "/usr/local/sbin",
        "/usr/local/bin",
        "/usr/sbin",
        "/usr/bin",
        "/sbin",
        "/bin",
        "/snap/bin",
        "/var/lib/flatpak/exports/bin",
        "/usr/games",
    ];
    dirs.iter().any(|d| Path::new(d).join(prog).exists())
        || home.join(".local/bin").join(prog).exists()
        || home
            .join(".local/share/flatpak/exports/bin")
            .join(prog)
            .exists()
}

#[cfg(not(target_os = "macos"))]
fn scan_services(home: &Path, _app_dirs: &[PathBuf]) -> Vec<Item> {
    let mut out = Vec::new();
    let sources = [
        (".config/autostart", "desktop", "Exec="),
        (".config/systemd/user", "service", "ExecStart="),
    ];
    for (dir, ext, key) in sources {
        let Ok(entries) = std::fs::read_dir(home.join(dir)) else {
            continue;
        };
        for e in entries.flatten().take(500) {
            let path = e.path();
            if path.extension().is_none_or(|x| x != ext) {
                continue;
            }
            if path
                .symlink_metadata()
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(true)
            {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.len() > 256 * 1024 {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Some(prog) = text
                .lines()
                .find_map(|l| l.trim().strip_prefix(key))
                .and_then(exec_program)
            else {
                continue;
            };
            // systemd specifiers (%h) and variables can't be resolved here:
            // never guess, never flag.
            if prog.contains('%') || prog.contains('$') || program_exists(&prog, home) {
                continue;
            }
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_string())
            else {
                continue;
            };
            if !is_safe_label(&name) {
                continue;
            }
            out.push(Item {
                id: format!("service:{name}"),
                kind: "service",
                name: name.clone(),
                display: display_path(home, &path),
                size: path_size(&path),
                busy: None,
                reason: Some("missing_program"),
                related: Vec::new(),
                service_label: (ext == "service").then_some(name),
                path,
            });
        }
    }
    out
}

// ------------------------------------------------------------------ scan + clean

pub fn default_app_dirs(home: &Path) -> Vec<PathBuf> {
    vec![PathBuf::from("/Applications"), home.join("Applications")]
}

pub fn scan(home: &Path, app_dirs: &[PathBuf], running: &HashSet<String>) -> Vec<Item> {
    let mut items = scan_services(home, app_dirs);
    items.extend(scan_caches(home, running));
    items
}

/// Validates a path just before it is moved to the Trash.
pub fn validate(home: &Path, p: &Path) -> Result<(), &'static str> {
    let meta = p.symlink_metadata().map_err(|_| "gone")?;
    if meta.file_type().is_symlink() {
        return Err("symlink");
    }
    let home_c = home.canonicalize().map_err(|_| "home")?;
    let p_c = p.canonicalize().map_err(|_| "gone")?;
    if p_c == home_c || !p_c.starts_with(&home_c) {
        return Err("outside home");
    }
    // Never touch the user's top-level folders themselves.
    let depth = p_c
        .strip_prefix(&home_c)
        .map(|r| r.components().count())
        .unwrap_or(0);
    if depth < 2 {
        return Err("too shallow");
    }
    Ok(())
}

#[derive(Serialize, Default, Debug)]
pub struct CleanReport {
    pub moved: usize,
    pub freed: u64,
    pub error: Option<String>,
}

/// Stops a leftover service (if loaded) so it does not keep running.
fn stop_service(label: &str) {
    if !is_safe_label(label) {
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let target = format!("gui/{}/{}", crate::platform::current_uid(), label);
        let _ = crate::util::run(
            "/bin/launchctl",
            &["bootout", &target],
            Duration::from_secs(5),
        );
    }
    #[cfg(not(target_os = "macos"))]
    {
        if label.ends_with(".service") {
            let _ = crate::util::run(
                "/usr/bin/systemctl",
                &["--user", "disable", "--now", "--", label],
                Duration::from_secs(8),
            );
        }
    }
}

pub fn clean(home: &Path, item: &Item, running: &HashSet<String>) -> CleanReport {
    let mut report = CleanReport::default();
    if item.kind == "cache" {
        if let Some(def) = CACHES.iter().find(|d| item.id == format!("cache:{}", d.id)) {
            if let Some(b) = def.busy.iter().find(|b| running.contains(**b)) {
                report.error = Some(format!("busy:{b}"));
                return report;
            }
        }
    }
    let mut paths: Vec<(&Path, u64)> = vec![(
        item.path.as_path(),
        if item.kind == "cache" {
            item.size
        } else {
            path_size(&item.path)
        },
    )];
    paths.extend(item.related.iter().map(|r| (r.path.as_path(), r.size)));
    for (p, _) in &paths {
        if let Err(e) = validate(home, p) {
            report.error = Some(e.to_string());
            return report;
        }
    }
    if let Some(label) = &item.service_label {
        stop_service(label);
    }
    for (p, size) in paths {
        match trash::move_to_trash(home, p) {
            Ok(()) => {
                report.moved += 1;
                report.freed += size;
            }
            Err(e) => {
                report.error = Some(e);
                break;
            }
        }
    }
    report
}

pub mod trash {
    use std::path::Path;

    /// Moves a file or folder to the user's Trash using Apple's API.
    #[cfg(target_os = "macos")]
    pub fn move_to_trash(_home: &Path, p: &Path) -> Result<(), String> {
        move_to_trash_at(p).map(|_| ())
    }

    /// Returns where the item ended up in the Trash.
    #[cfg(target_os = "macos")]
    pub fn move_to_trash_at(p: &Path) -> Result<Option<std::path::PathBuf>, String> {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let s = p.to_str().ok_or("non-utf8 path")?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(s));
        let mut out = None;
        NSFileManager::defaultManager()
            .trashItemAtURL_resultingItemURL_error(&url, Some(&mut out))
            .map_err(|e| e.localizedDescription().to_string())?;
        Ok(out
            .and_then(|u| u.path())
            .map(|p| std::path::PathBuf::from(p.to_string())))
    }

    /// freedesktop.org Trash spec, home trash only. Refuses (instead of
    /// copying) when the item is on another filesystem.
    #[cfg(not(target_os = "macos"))]
    pub fn move_to_trash(home: &Path, p: &Path) -> Result<(), String> {
        use std::io::Write;
        use std::os::unix::fs::MetadataExt;
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(std::path::PathBuf::from)
            .filter(|d| d.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        let trash = data.join("Trash");
        let files = trash.join("files");
        let info = trash.join("info");
        std::fs::create_dir_all(&files).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&info).map_err(|e| e.to_string())?;
        let src_dev = p.symlink_metadata().map_err(|e| e.to_string())?.dev();
        let dst_dev = files.metadata().map_err(|e| e.to_string())?.dev();
        if src_dev != dst_dev {
            return Err("different filesystem".into());
        }
        let base = p
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("bad name")?
            .to_string();
        for i in 0..1000 {
            let name = if i == 0 {
                base.clone()
            } else {
                format!("{base}.{i}")
            };
            let info_path = info.join(format!("{name}.trashinfo"));
            let Ok(mut f) = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&info_path)
            else {
                continue;
            };
            let now = chrono_like_now();
            let encoded: String = p
                .to_string_lossy()
                .bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect();
            if writeln!(f, "[Trash Info]\nPath={encoded}\nDeletionDate={now}").is_err() {
                let _ = std::fs::remove_file(&info_path);
                return Err("cannot write trash info".into());
            }
            let dest = files.join(&name);
            if dest.symlink_metadata().is_ok() {
                let _ = std::fs::remove_file(&info_path);
                continue;
            }
            return match std::fs::rename(p, &dest) {
                Ok(()) => Ok(()),
                Err(e) => {
                    let _ = std::fs::remove_file(&info_path);
                    Err(e.to_string())
                }
            };
        }
        Err("trash is full of name clashes".into())
    }

    #[cfg(not(target_os = "macos"))]
    fn chrono_like_now() -> String {
        // RFC 3339 local-ish timestamp without extra dependencies (UTC).
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
        let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
        // Civil-from-days (Howard Hinnant).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let mo = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(mo <= 2);
        format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway fake home: tests never look at the real one.
    fn fake_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ferah-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    fn write_big(p: &Path, kb: usize) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![7u8; kb * 1024]).unwrap();
    }

    #[test]
    fn vendor_and_labels() {
        assert_eq!(vendor_of("com.figma.agent").as_deref(), Some("com.figma"));
        assert_eq!(vendor_of("figma").as_deref(), None);
        assert!(is_safe_label("com.figma.agent"));
        assert!(!is_safe_label("x; rm -rf /"));
        assert!(!is_safe_label("-flag"));
        assert_eq!(
            exec_program("-/usr/bin/foo --bar").as_deref(),
            Some("/usr/bin/foo")
        );
        assert_eq!(exec_program("\"/opt/x\" a").as_deref(), Some("/opt/x"));
    }

    #[test]
    fn agent_classification() {
        let home = fake_home("agents");
        let helper = home
            .join("Library/Application Support/Figma/FigmaAgent.app/Contents/MacOS/figma_agent");
        write_big(&helper, 1);
        let helper = helper.to_str().unwrap().to_string();
        let mut installed = HashSet::new();

        // Figma.app is gone but its agent remains: leftover.
        assert_eq!(
            classify_agent(&home, "com.figma.agent", Some(&helper), &installed),
            Some("app_removed")
        );
        // While Figma is installed it is not.
        installed.insert("com.figma.desktop".to_string());
        assert_eq!(
            classify_agent(&home, "com.figma.agent", Some(&helper), &installed),
            None
        );
        // Vendor id differs from the app's, but the app is installed by name: not a leftover.
        let dbx = home.join("Library/Application Support/Dropbox/DropboxUpdater");
        write_big(&dbx, 1);
        let dbx = dbx.to_str().unwrap().to_string();
        let mut with_dropbox = HashSet::new();
        with_dropbox.insert("com.getdropbox.dropbox".to_string());
        with_dropbox.insert("name:dropbox".to_string());
        assert_eq!(
            classify_agent(
                &home,
                "com.dropbox.dropboxmacupdate.agent",
                Some(&dbx),
                &with_dropbox
            ),
            None
        );
        // ...and once Dropbox is really gone it is flagged.
        assert_eq!(
            classify_agent(
                &home,
                "com.dropbox.dropboxmacupdate.agent",
                Some(&dbx),
                &HashSet::new()
            ),
            Some("app_removed")
        );
        // Program file deleted: leftover regardless of vendor.
        assert_eq!(
            classify_agent(
                &home,
                "com.example.sync",
                Some("/nonexistent/ferah/test"),
                &installed
            ),
            Some("missing_program")
        );
        // Unmounted external drives are not "missing".
        assert_eq!(
            classify_agent(
                &home,
                "com.example.ext",
                Some("/Volumes/USB/tool"),
                &installed
            ),
            None
        );
        // Apple agents and tools outside ~/Library (e.g. Homebrew) are never flagged.
        assert_eq!(
            classify_agent(
                &home,
                "com.apple.something",
                Some("/nonexistent"),
                &installed
            ),
            None
        );
        assert_eq!(
            classify_agent(
                &home,
                "homebrew.mxcl.postgresql",
                Some("/bin/sh"),
                &installed
            ),
            None
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn caches_scan_and_busy() {
        let home = fake_home("caches");
        let def = &CACHES[0];
        write_big(&home.join(def.rel).join("a/b/blob"), 2048);
        let items = scan_caches(&home, &HashSet::new());
        let item = items
            .iter()
            .find(|i| i.id == format!("cache:{}", def.id))
            .expect("cache found");
        assert!(item.size >= 2 * 1024 * 1024);
        assert!(item.display.starts_with("~/"));
        assert!(item.busy.is_none());

        if let Some(b) = def.busy.first() {
            let running: HashSet<String> = [b.to_string()].into();
            let items = scan_caches(&home, &running);
            let busy_item = items.iter().find(|i| i.id == item.id).unwrap();
            assert_eq!(busy_item.busy.as_deref(), Some(*b));
            let r = clean(&home, busy_item, &running);
            assert_eq!(r.moved, 0);
            assert!(r.error.unwrap().starts_with("busy:"));
            assert!(item.path.exists(), "busy cache must not be touched");
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn validation_refuses_dangerous_paths() {
        let home = fake_home("validate");
        std::fs::create_dir_all(home.join("Library/Caches/x")).unwrap();
        assert!(validate(&home, &home).is_err());
        assert!(
            validate(&home, &home.join("Library")).is_err(),
            "top-level folders are refused"
        );
        assert!(validate(&home, Path::new("/usr/bin")).is_err());
        assert!(validate(&home, &home.join("Library/Caches/x")).is_ok());
        // A symlink pointing outside home is refused.
        let link = home.join("Library/Caches/link");
        std::os::unix::fs::symlink("/usr", &link).unwrap();
        assert!(validate(&home, &link).is_err());
        // ".." tricks resolve outside and are refused.
        assert!(validate(&home, &home.join("Library/Caches/../../..")).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Moves a throwaway file to the real macOS Trash with Apple's API, checks
    /// it arrived, then removes exactly that file from the Trash again.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn macos_trash_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ferah-trash-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("ferah-trash-test.txt");
        std::fs::write(&f, b"ferah test").unwrap();
        let dest = trash::move_to_trash_at(&f).unwrap().expect("resulting url");
        assert!(!f.exists(), "source still exists");
        assert!(dest.exists(), "not in Trash");
        assert_eq!(std::fs::read(&dest).unwrap(), b"ferah test");
        assert!(dest
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("ferah-trash-test"));
        std::fs::remove_file(&dest).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn linux_trash_roundtrip() {
        let home = fake_home("trash");
        std::env::remove_var("XDG_DATA_HOME");
        let victim = home.join(".cache/pip/http/blob");
        write_big(&victim, 4);
        let dir = home.join(".cache/pip");
        trash::move_to_trash(&home, &dir).unwrap();
        assert!(!dir.exists());
        assert!(home.join(".local/share/Trash/files/pip/http/blob").exists());
        let info =
            std::fs::read_to_string(home.join(".local/share/Trash/info/pip.trashinfo")).unwrap();
        assert!(info.contains("Path=") && info.contains("DeletionDate="));
        let _ = std::fs::remove_dir_all(&home);
    }
}
