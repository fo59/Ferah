//! User settings and user themes. All input from disk or the UI is
//! validated and clamped; unknown values fall back to safe defaults.

use crate::categories::Category;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 256 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub language: String,
    pub theme: String,
    pub refresh_ms: u64,
    pub tray: String,
    pub temp_unit: String,
    pub relax: Vec<Category>,
    pub always_on_top: bool,
    pub hide_on_blur: bool,
    pub escalate: bool,
    pub widget: bool,
    pub notify: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "auto".into(),
            theme: "glass-dark".into(),
            refresh_ms: 2000,
            tray: "both".into(),
            temp_unit: "c".into(),
            relax: vec![Category::Ai],
            always_on_top: false,
            hide_on_blur: true,
            escalate: true,
            widget: false,
            notify: true,
        }
    }
}

impl Settings {
    pub fn sanitize(mut self) -> Self {
        let d = Settings::default();
        if !matches!(self.language.as_str(), "auto" | "en" | "tr") {
            self.language = d.language;
        }
        if !is_safe_ident(&self.theme) {
            self.theme = d.theme;
        }
        self.refresh_ms = self.refresh_ms.clamp(500, 10_000);
        if !matches!(self.tray.as_str(), "cpu" | "mem" | "both" | "icon") {
            self.tray = d.tray;
        }
        if !matches!(self.temp_unit.as_str(), "c" | "f") {
            self.temp_unit = d.temp_unit;
        }
        // Never allow "relax" to target system processes.
        self.relax.retain(|c| *c != Category::System);
        self.relax.sort_by_key(|c| *c as u8);
        self.relax.dedup();
        self
    }

    pub fn load(dir: &Path) -> Self {
        read_limited(&dir.join("settings.json"))
            .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .unwrap_or_default()
            .sanitize()
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join("settings.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, dir.join("settings.json"))
    }
}

fn read_limited(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn is_safe_ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A user theme is a JSON file in `<config>/themes/<id>.json`:
/// `{ "name": "My theme", "dark": true, "vars": { "--accent": "#ff7a59" } }`.
/// Only CSS custom properties with plain color/length values are accepted,
/// so a theme can never inject CSS rules, load URLs or run code.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UserTheme {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub dark: bool,
    pub vars: BTreeMap<String, String>,
}

fn yes() -> bool {
    true
}

pub fn themes_dir(config: &Path) -> PathBuf {
    config.join("themes")
}

fn is_safe_var_name(k: &str) -> bool {
    k.len() <= 40
        && k.starts_with("--")
        && k[2..]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn is_safe_css_value(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    v.len() <= 120
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || " #%.,()-+/".contains(c))
        && !lower.contains("url")
        && !lower.contains("expression")
        && !lower.contains("image")
        && !lower.contains("var")
}

pub fn load_user_themes(config: &Path) -> Vec<UserTheme> {
    let Ok(entries) = std::fs::read_dir(themes_dir(config)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten().take(64) {
        let path = e.path();
        if path.extension().and_then(|x| x.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| is_safe_ident(s))
        else {
            continue;
        };
        let Some(mut theme) =
            read_limited(&path).and_then(|s| serde_json::from_str::<UserTheme>(&s).ok())
        else {
            continue;
        };
        theme.id = format!("user-{id}");
        theme.name = theme
            .name
            .chars()
            .filter(|c| !c.is_control())
            .take(40)
            .collect();
        theme
            .vars
            .retain(|k, v| is_safe_var_name(k) && is_safe_css_value(v));
        theme.vars = theme.vars.into_iter().take(64).collect();
        out.push(theme);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_clamps() {
        let s = Settings {
            refresh_ms: 1,
            theme: "../../etc".into(),
            relax: vec![Category::System, Category::Ai, Category::Ai],
            tray: "x".into(),
            ..Default::default()
        }
        .sanitize();
        assert_eq!(s.refresh_ms, 500);
        assert_eq!(s.theme, "glass-dark");
        assert_eq!(s.relax, vec![Category::Ai]);
        assert_eq!(s.tray, "both");
    }

    #[test]
    fn css_values() {
        assert!(is_safe_css_value("#ff7a59"));
        assert!(is_safe_css_value("rgba(20, 22, 30, 0.6)"));
        assert!(!is_safe_css_value("url(//evil.example)"));
        assert!(!is_safe_css_value("red; } body { display:none"));
        assert!(!is_safe_css_value("var(--x)"));
        assert!(is_safe_var_name("--accent-2"));
        assert!(!is_safe_var_name("color"));
    }
}
