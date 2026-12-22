//! Classifies processes into developer-oriented categories and derives
//! human-friendly group labels.
//!
//! Privacy note: command lines can contain secrets (tokens, passwords).
//! They are only inspected in-process here; the UI only ever receives a
//! short, derived hint (e.g. the script or package name), never the raw
//! command line.

use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Ai,
    Container,
    Simulator,
    Database,
    Ide,
    Build,
    Browser,
    Runtime,
    Apps,
    System,
}

const AI: &[&str] = &[
    "ollama",
    "lm studio",
    "lmstudio",
    "lms",
    "llama-server",
    "llama-cli",
    "llama.cpp",
    "llamafile",
    "vllm",
    "koboldcpp",
    "text-generation-webui",
    "text-generation-launcher",
    "comfyui",
    "stable-diffusion-webui",
    "invokeai",
    "mlx_lm",
    "mlx-lm",
    "mlx",
    "localai",
    "local-ai",
    "gpt4all",
    "jan",
    "msty",
    "anythingllm",
    "open-webui",
    "whisper",
    "whisper.cpp",
    "whisper-server",
    "tabby",
    "transformers",
    "diffusers",
    "torchrun",
    "sglang",
    "exllamav2",
];

const CONTAINER: &[&str] = &[
    "docker",
    "com.docker",
    "docker desktop",
    "orbstack",
    "orbstack helper",
    "colima",
    "lima",
    "limactl",
    "qemu",
    "qemu-system-aarch64",
    "qemu-system-x86_64",
    "podman",
    "podman machine",
    "rancher desktop",
    "containerd",
    "dockerd",
    "com.apple.virtualization.virtualmachine",
    "vpnkit",
    "utm",
    "parallels desktop",
    "vmware fusion",
    "virtualbox",
    "vboxheadless",
    "kubelet",
    "minikube",
    "k3s",
    "lxd",
    "incus",
];

const SIMULATOR: &[&str] = &[
    "simulator",
    "launchd_sim",
    "emulator",
    "crashpad_handler_sim",
];

const DATABASE: &[&str] = &[
    "postgres",
    "postgresql",
    "mysqld",
    "mariadbd",
    "redis-server",
    "valkey-server",
    "mongod",
    "clickhouse",
    "clickhouse-server",
    "elasticsearch",
    "opensearch",
    "kafka",
    "zookeeper",
    "rabbitmq-server",
    "memcached",
    "cockroach",
    "influxd",
    "minio",
    "etcd",
    "neo4j",
    "cassandra",
    "qdrant",
    "meilisearch",
    "typesense",
    "chroma",
    "weaviate",
    "milvus",
    "surreal",
    "dragonfly",
];

const IDE: &[&str] = &[
    "visual studio code",
    "code",
    "code helper",
    "code - insiders",
    "vscodium",
    "codium",
    "cursor",
    "windsurf",
    "zed",
    "zed-editor",
    "xcode",
    "intellij idea",
    "idea",
    "pycharm",
    "webstorm",
    "goland",
    "rider",
    "clion",
    "rubymine",
    "phpstorm",
    "datagrip",
    "rustrover",
    "android studio",
    "fleet",
    "sublime text",
    "sublime_text",
    "nova",
    "emacs",
    "nvim",
    "helix",
    "rust-analyzer",
    "gopls",
    "tsserver",
    "typescript-language-server",
    "pyright",
    "pyright-langserver",
    "basedpyright",
    "sourcekit-lsp",
    "sourcekitservice",
    "clangd",
    "jdtls",
    "kotlin-language-server",
    "lua-language-server",
    "tailwindcss-language-server",
    "copilot-language-server",
    "zls",
    "elixir-ls",
    "kate",
    "gnome-builder",
];

const BUILD: &[&str] = &[
    "cargo",
    "rustc",
    "clang",
    "clang++",
    "swift-frontend",
    "swift-build",
    "swiftc",
    "gcc",
    "g++",
    "cc1",
    "cc1plus",
    "ld",
    "ld64",
    "gradle",
    "gradledaemon",
    "kotlincompiledaemon",
    "make",
    "ninja",
    "cmake",
    "xcodebuild",
    "xcbbuildservice",
    "bazel",
    "buck2",
    "tsc",
    "esbuild",
    "webpack",
    "turbo",
    "sccache",
    "mold",
    "go-build",
];

const BROWSER: &[&str] = &[
    "google chrome",
    "chrome",
    "chromium",
    "chromium-browser",
    "firefox",
    "firefox-esr",
    "safari",
    "arc",
    "brave browser",
    "brave",
    "microsoft edge",
    "opera",
    "vivaldi",
    "zen",
    "zen browser",
    "orion",
    "com.apple.webkit.webcontent",
    "librewolf",
    "floorp",
    "epiphany",
];

const RUNTIME_PREFIX: &[&str] = &[
    "node", "bun", "deno", "python", "ruby", "java", "php", "dotnet", "perl", "beam.smp",
];
const RUNTIME_NAMES: &[&str] = &[
    "vite",
    "next-server",
    "nodemon",
    "uvicorn",
    "gunicorn",
    "puma",
    "air",
    "hugo",
    "rails",
];

/// Interpreters whose real identity lives in their arguments.
const INTERPRETERS: &[&str] = &[
    "node", "bun", "deno", "python", "ruby", "java", "php", "perl",
];

/// Processes the app will never signal, even if owned by the user:
/// killing them would log the user out, break the desktop or close their
/// terminal sessions.
const PROTECTED: &[&str] = &[
    // macOS
    "launchd",
    "kernel_task",
    "windowserver",
    "loginwindow",
    "finder",
    "dock",
    "systemuiserver",
    "controlcenter",
    "notificationcenter",
    "coreaudiod",
    "cfprefsd",
    "distnoted",
    "usernoted",
    "coreservicesd",
    "tccd",
    "securityd",
    "trustd",
    "sharingd",
    "universalcontrol",
    "talagent",
    "secd",
    "keychain access",
    "spotlight",
    "mds",
    "mds_stores",
    "mdworker_shared",
    "backupd",
    "softwareupdated",
    "fseventsd",
    // Linux
    "systemd",
    "init",
    "kthreadd",
    "xorg",
    "xwayland",
    "gnome-shell",
    "gnome-session-binary",
    "kwin_wayland",
    "kwin_x11",
    "plasmashell",
    "pipewire",
    "pipewire-pulse",
    "wireplumber",
    "pulseaudio",
    "dbus-daemon",
    "dbus-broker",
    "gdm",
    "sddm",
    "lightdm",
    "polkitd",
    "networkmanager",
    "xdg-desktop-portal",
    "gnome-keyring-daemon",
    "kded6",
    "kded5",
    // Shells, terminals, agents: closing these would lose the user's work.
    "zsh",
    "bash",
    "fish",
    "sh",
    "dash",
    "nu",
    "tmux",
    "tmux: server",
    "screen",
    "terminal",
    "iterm2",
    "ghostty",
    "alacritty",
    "kitty",
    "wezterm",
    "wezterm-gui",
    "warp",
    "konsole",
    "gnome-terminal-server",
    "ssh",
    "sshd",
    "ssh-agent",
    "gpg-agent",
    "login",
    "sudo",
];

/// Matches `kw` in `hay` only at word boundaries, so that e.g. "llama"
/// does not match "ollama".
pub fn word_match(hay: &str, kw: &str) -> bool {
    let hb = hay.as_bytes();
    for (i, _) in hay.match_indices(kw) {
        let before_ok = i == 0 || !hb[i - 1].is_ascii_alphanumeric();
        let end = i + kw.len();
        let after_ok = end >= hb.len() || !hb[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

fn any(hay: &str, list: &[&str]) -> bool {
    list.iter().any(|kw| word_match(hay, kw))
}

pub fn is_protected(proc_name_lower: &str) -> bool {
    PROTECTED.contains(&proc_name_lower)
}

/// OS components (macOS frameworks, system daemons, systemd helpers) are
/// never offered for termination, even when they run as the user.
const OS_PREFIXES: &[&str] = &[
    "/System/",
    "/usr/libexec/",
    "/usr/sbin/",
    "/sbin/",
    "/Library/Apple/",
    "/usr/lib/systemd/",
    "/lib/systemd/",
    "/usr/lib/xorg/",
    "/usr/lib/gnome-",
    "/usr/lib/polkit",
    "/usr/lib/at-spi",
    "/usr/lib/evolution",
    "/usr/lib/tracker",
    "/usr/lib/gvfs",
    "/usr/lib/dconf",
];

/// System-provided processes that are nevertheless safe and useful to stop
/// (the Apple Virtualization VM is what Docker Desktop / OrbStack / Colima run in).
const OS_ALLOWED: &[&str] = &["com.apple.virtualization.virtualmachine"];

pub fn is_os_component(exe: Option<&Path>, proc_name_lower: &str) -> bool {
    if OS_ALLOWED.contains(&proc_name_lower) {
        return false;
    }
    exe.and_then(|e| e.to_str())
        .is_some_and(|p| OS_PREFIXES.iter().any(|pre| p.starts_with(pre)))
}

pub fn is_interpreter(proc_name_lower: &str) -> bool {
    INTERPRETERS.iter().any(|p| {
        proc_name_lower == *p
            || (proc_name_lower.starts_with(p)
                && proc_name_lower[p.len()..]
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '.'))
    })
}

/// `label` is the group label (lowercase), `proc_name` the executable name
/// (lowercase), `cmd` the lowercase command line (only inspected for
/// interpreter processes).
pub fn classify(label: &str, proc_name: &str, cmd: Option<&str>) -> Category {
    let check = |list: &[&str]| any(label, list) || any(proc_name, list);
    if check(AI) || cmd.is_some_and(|c| any(c, AI)) {
        return Category::Ai;
    }
    if check(CONTAINER) {
        return Category::Container;
    }
    if check(SIMULATOR) {
        return Category::Simulator;
    }
    if check(DATABASE) || cmd.is_some_and(|c| any(c, DATABASE)) {
        return Category::Database;
    }
    if check(IDE) {
        return Category::Ide;
    }
    if check(BUILD) || cmd.is_some_and(|c| any(c, &["gradledaemon", "kotlincompiledaemon"])) {
        return Category::Build;
    }
    if check(BROWSER) {
        return Category::Browser;
    }
    if is_interpreter(proc_name)
        || RUNTIME_PREFIX.iter().any(|p| proc_name.starts_with(p))
        || any(proc_name, RUNTIME_NAMES)
    {
        return Category::Runtime;
    }
    Category::Apps
}

/// Returns (group key, display label).
pub fn group_identity(name: &str, exe: Option<&Path>, cmd: &[OsString]) -> (String, String) {
    if let Some(app) = exe.and_then(app_bundle_name) {
        return (format!("app:{app}"), app);
    }
    let lower = name.to_lowercase();
    if is_interpreter(&lower) {
        if let Some(hint) = script_hint(cmd) {
            let label = format!("{name} · {hint}");
            return (format!("int:{label}"), label);
        }
    }
    (
        format!("bin:{name}"),
        friendly_name(name).unwrap_or(name).to_string(),
    )
}

/// Readable labels for well-known processes with cryptic names.
fn friendly_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "com.apple.Virtualization.VirtualMachine" => "Virtual machine (Docker / VMs)",
        "com.apple.WebKit.WebContent" => "WebKit pages (Safari & web views)",
        "com.apple.WebKit.GPU" => "WebKit GPU",
        "com.apple.WebKit.Networking" => "WebKit networking",
        "com.docker.backend" | "com.docker.build" | "com.docker.vpnkit" => "Docker",
        "launchd_sim" => "iOS Simulator",
        "kernel_task" => "macOS kernel",
        _ => return None,
    })
}

/// "/Applications/Google Chrome.app/Contents/Frameworks/…" -> "Google Chrome".
/// Uses the outermost bundle so helper apps fold into their parent app.
fn app_bundle_name(exe: &Path) -> Option<String> {
    let s = exe.to_str()?;
    let idx = s.find(".app/")?;
    let start = s[..idx].rfind('/').map(|i| i + 1).unwrap_or(0);
    let name = &s[start..idx];
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Flags that take a separate value argument we must skip.
const VALUE_FLAGS: &[&str] = &[
    "-cp",
    "-classpath",
    "--class-path",
    "-X",
    "-W",
    "--require",
    "-r",
    "--import",
    "--loader",
    "--inspect-port",
    "--max-old-space-size",
    "--env-file",
];

fn script_hint(cmd: &[OsString]) -> Option<String> {
    let args: Vec<String> = cmd
        .iter()
        .skip(1)
        .take(24)
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "-m" | "-jar" => return args.get(i + 1).map(|v| truncate(&pretty_path(v), 40)),
            "-c" | "-e" | "--eval" => return None,
            _ if VALUE_FLAGS.contains(&a) => {
                i += 2;
                continue;
            }
            _ if a.starts_with('-') => {
                i += 1;
                continue;
            }
            // Deno / bun subcommands such as `deno run main.ts`.
            "run" | "x" | "exec" | "serve" | "task" if i == 0 => {
                i += 1;
                continue;
            }
            _ => return Some(truncate(&pretty_path(a), 40)),
        }
    }
    None
}

fn pretty_path(p: &str) -> String {
    if let Some(idx) = p.rfind("node_modules/") {
        let rest = &p[idx + "node_modules/".len()..];
        let mut parts = rest.split('/');
        let mut first = parts.next().unwrap_or("");
        if first == ".bin" {
            first = parts.next().unwrap_or(first);
        }
        if first.starts_with('@') {
            if let Some(second) = parts.next() {
                return format!("{first}/{second}");
            }
        }
        return first.to_string();
    }
    let trimmed = p.trim_end_matches('/');
    let mut comps = trimmed.rsplit('/');
    let file = comps.next().unwrap_or(trimmed);
    match comps.next() {
        Some(dir)
            if !dir.is_empty()
                && !matches!(
                    file,
                    "main.py"
                        | "index.js"
                        | "app.py"
                        | "server.js"
                        | "main.js"
                        | "index.ts"
                        | "main.ts"
                ) =>
        {
            file.to_string()
        }
        Some(dir) if !dir.is_empty() => format!("{dir}/{file}"),
        _ => file.to_string(),
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max - 1).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_boundaries() {
        assert!(word_match(
            "/applications/ollama.app/contents/resources/ollama",
            "ollama"
        ));
        assert!(!word_match("ollama", "llama"));
        assert!(word_match("com.docker.backend", "docker"));
        assert!(word_match("mlx_lm.server", "mlx"));
    }

    #[test]
    fn classification() {
        assert_eq!(classify("ollama", "ollama", None), Category::Ai);
        assert_eq!(
            classify("docker", "com.docker.backend", None),
            Category::Container
        );
        assert_eq!(
            classify("visual studio code", "code helper (plugin)", None),
            Category::Ide
        );
        assert_eq!(
            classify("node · vite", "node", Some("node vite")),
            Category::Runtime
        );
        assert_eq!(
            classify(
                "python3.12 · comfyui/main.py",
                "python3.12",
                Some("python3.12 comfyui/main.py")
            ),
            Category::Ai
        );
        assert_eq!(classify("postgres", "postgres", None), Category::Database);
        assert_eq!(
            classify("google chrome", "google chrome helper", None),
            Category::Browser
        );
        assert_eq!(classify("slack", "slack", None), Category::Apps);
    }

    #[test]
    fn bundles_and_hints() {
        let exe = Path::new("/Applications/Google Chrome.app/Contents/Frameworks/X.framework/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper");
        assert_eq!(app_bundle_name(exe).as_deref(), Some("Google Chrome"));
        let cmd: Vec<OsString> = [
            "node",
            "--max-old-space-size",
            "4096",
            "/p/node_modules/vite/bin/vite.js",
            "--port",
            "3000",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        assert_eq!(script_hint(&cmd).as_deref(), Some("vite"));
        let cmd: Vec<OsString> = ["python3", "-m", "uvicorn", "app:app"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(script_hint(&cmd).as_deref(), Some("uvicorn"));
        let cmd: Vec<OsString> = ["python3", "/home/u/ComfyUI/main.py"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(script_hint(&cmd).as_deref(), Some("ComfyUI/main.py"));
    }

    #[test]
    fn protection() {
        assert!(is_protected("windowserver"));
        assert!(is_protected("zsh"));
        assert!(!is_protected("ollama"));
        assert!(is_interpreter("python3.12"));
        assert!(!is_interpreter("pythonista"));
        assert!(is_os_component(
            Some(Path::new(
                "/System/Library/CoreServices/Dock.app/Contents/MacOS/Dock"
            )),
            "dock"
        ));
        assert!(is_os_component(
            Some(Path::new("/usr/libexec/trustd")),
            "trustd"
        ));
        assert!(!is_os_component(
            Some(Path::new("/System/Library/Frameworks/Virtualization.framework/Versions/A/XPCServices/com.apple.Virtualization.VirtualMachine.xpc/Contents/MacOS/com.apple.Virtualization.VirtualMachine")),
            "com.apple.virtualization.virtualmachine"
        ));
        assert!(!is_os_component(
            Some(Path::new("/opt/homebrew/bin/ollama")),
            "ollama"
        ));
    }
}
