//! Randomized robustness tests: every parser that sees data from outside
//! (other programs, the OS, files, the network, the UI) is fed tens of
//! thousands of random and malformed inputs. In release builds a panic
//! aborts the app, so "never panics" is a security property here.

use std::ffi::OsString;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn string(&mut self, max: usize) -> String {
        const PIECES: &[&str] = &[
            "a",
            "Z",
            "0",
            "9",
            ".",
            "/",
            ":",
            "*",
            "[",
            "]",
            "{",
            "}",
            "\"",
            "'",
            "<",
            ">",
            "&",
            ";",
            "=",
            " ",
            "\n",
            "\r\n",
            "\t",
            "\0",
            "-",
            "--",
            "|",
            "%",
            "$",
            "\\",
            "é",
            "ğ",
            "日本",
            "🙂",
            "\u{202e}",
            "p",
            "n",
            "f",
            "0A",
            "url(",
            "var(",
            "node_modules/",
            ".app/",
            "..",
            "~",
            "http://",
            "0x",
            "FFFF",
            "127.0.0.1",
            "::1",
            "\"CurrentCapacity\" = ",
            "\"MaxCapacity\" = ",
            "18446744073709551615",
            "-1",
            "Yes",
            "No",
        ];
        let len = self.below(max + 1);
        (0..len).map(|_| PIECES[self.below(PIECES.len())]).collect()
    }
}

const ROUNDS: usize = 20_000;

#[test]
fn parsers_never_panic() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..ROUNDS {
        let s = r.string(40);
        let _ = crate::ports::parse_lsof(&s);
        let _ = crate::ports::parse_proc_net_tcp(&s, r.below(2) == 0);
        let _ = crate::ports::is_loopback(&s);
        let _ = crate::battery::parse_ioreg(&s);
        let _ = crate::security::parse_filevault(&s);
        let _ = crate::security::parse_firewall(&s);
        let _ = crate::security::parse_sip(&s);
        let _ = crate::security::parse_gatekeeper(&s);
        let _ = crate::ollama::parse_loaded(&s);
        let _ = crate::ollama::parse_installed(&s);
        let _ = crate::cleaner::vendor_of(&s);
        let _ = crate::cleaner::exec_program(&s);
        let _ = crate::categories::word_match(&s, &r.string(4));
        let _ = crate::categories::is_interpreter(&s);
        let _ = crate::categories::classify(&s, &r.string(8), Some(&s));
        let cmd: Vec<OsString> = (0..r.below(6))
            .map(|_| OsString::from(r.string(12)))
            .collect();
        let exe = r.string(30);
        let _ = crate::categories::group_identity(&s, Some(std::path::Path::new(&exe)), &cmd);
        let _ = serde_json::from_str::<crate::settings::Settings>(&s).map(|x| x.sanitize());
    }
}

#[test]
fn ollama_chunked_and_json_never_panic() {
    let mut r = Rng(42);
    for _ in 0..ROUNDS {
        let s = r.string(30);
        let _ = crate::ollama::fuzz_dechunk(&s);
        // Valid-looking JSON with hostile names: unsafe names must be dropped.
        let name = r.string(10).replace('"', "");
        let body = format!(r#"{{"models":[{{"name":"{name}","size":1}}]}}"#);
        for m in crate::ollama::parse_loaded(&body) {
            assert!(m
                .name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.:/@".contains(c)));
        }
    }
}

#[test]
fn accepted_theme_values_are_inert() {
    let mut r = Rng(7);
    for _ in 0..ROUNDS * 2 {
        let v = r.string(10);
        if crate::settings::is_safe_css_value(&v) {
            let l = v.to_lowercase();
            for bad in [
                "url",
                "var",
                ";",
                "{",
                "}",
                "<",
                ">",
                "\"",
                "'",
                "\\",
                "@",
                ":",
                "\n",
                "expression",
                "image",
            ] {
                assert!(!l.contains(bad), "accepted dangerous css value {v:?}");
            }
        }
    }
}

#[test]
fn sanitized_settings_are_always_valid() {
    let mut r = Rng(99);
    let langs = ["auto", "en", "tr", "xx", "", "../"];
    for _ in 0..ROUNDS {
        let json = format!(
            r#"{{"language":"{}","theme":"{}","refresh_ms":{},"relax":["system","ai","{}"],"tray":"{}"}}"#,
            langs[r.below(langs.len())],
            r.string(6).replace(['"', '\\'], ""),
            r.next() % 100_000,
            r.string(4).replace(['"', '\\'], ""),
            r.string(4).replace(['"', '\\'], ""),
        );
        if let Ok(s) = serde_json::from_str::<crate::settings::Settings>(&json) {
            let s = s.sanitize();
            assert!((500..=10_000).contains(&s.refresh_ms));
            assert!(matches!(s.language.as_str(), "auto" | "en" | "tr"));
            assert!(matches!(s.tray.as_str(), "cpu" | "mem" | "both" | "icon"));
            assert!(!s.relax.contains(&crate::categories::Category::System));
            assert!(s
                .theme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        }
    }
}

/// The cleaner must never accept a path outside the (fake) home, the home
/// itself, a top-level folder, or anything reached through a symlink.
#[test]
fn cleaner_validation_holds_for_random_paths() {
    let home = std::env::temp_dir().join(format!("ferah-fuzz-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("Library/Caches/a/b")).unwrap();
    std::fs::create_dir_all(home.join(".cache/x")).unwrap();
    std::os::unix::fs::symlink("/", home.join("Library/Caches/root-link")).unwrap();
    std::os::unix::fs::symlink("/usr", home.join(".cache/usr-link")).unwrap();
    let home = home.canonicalize().unwrap();
    let parts = [
        "Library",
        "Caches",
        "a",
        "b",
        "..",
        ".",
        "root-link",
        ".cache",
        "x",
        "usr-link",
        "bin",
        "etc",
        "",
    ];
    let mut r = Rng(1234);
    for _ in 0..ROUNDS {
        let mut p = if r.below(5) == 0 {
            std::path::PathBuf::from("/")
        } else {
            home.clone()
        };
        for _ in 0..r.below(6) {
            p.push(parts[r.below(parts.len())]);
        }
        if crate::cleaner::validate(&home, &p).is_ok() {
            let c = p.canonicalize().unwrap();
            assert!(c.starts_with(&home) && c != home, "escaped home: {p:?}");
            assert!(
                c.strip_prefix(&home).unwrap().components().count() >= 2,
                "too shallow: {p:?}"
            );
            assert!(
                !p.symlink_metadata().unwrap().file_type().is_symlink(),
                "symlink accepted: {p:?}"
            );
            let rel = c
                .strip_prefix(&home)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            assert!(!rel.contains("link"), "resolved through a symlink: {p:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// The killer must refuse every target that is not a verified process of
/// ours: random pids and start times never get signalled.
#[test]
fn killer_refuses_random_targets() {
    let mut r = Rng(5555);
    let targets: Vec<(u32, u64)> = (0..400)
        .map(|_| (r.next() as u32 % 4_000_000, r.next() % 1000))
        .collect();
    let report = crate::killer::terminate(targets, false);
    assert_eq!(
        report.signalled, 0,
        "a random (pid, start) pair was signalled"
    );
}
