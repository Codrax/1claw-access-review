// settings.json in the config dir, 0600 on unix. The api key is only kept
// with "remember me".

use crate::api::{DEFAULT_BASE_URL, KeyKind};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub base_url: String,
    pub kind: KeyKind,
    pub dark: bool,
    pub seed: [u8; 3],
    pub remember: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.into(),
            kind: KeyKind::User,
            dark: true,
            seed: [0xB2, 0x3A, 0x48],
            remember: false,
            api_key: String::new(),
        }
    }
}

pub fn dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("co", "1claw", "access-review").map(|d| d.config_dir().to_path_buf())
}

fn read<T: for<'de> Deserialize<'de> + Default>(name: &str) -> T {
    dir().and_then(|d| std::fs::read_to_string(d.join(name)).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write(name: &str, s: &str) {
    let Some(d) = dir() else { return };
    let _ = std::fs::create_dir_all(&d);
    let p = d.join(name);
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&p) {
            let _ = f.set_permissions(std::fs::Permissions::from_mode(0o600));
            let _ = f.write_all(s.as_bytes());
        }
    }
    #[cfg(not(unix))]
    let _ = std::fs::write(p, s);
}

impl Settings {
    pub fn load() -> Self {
        read("settings.json")
    }

    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            write("settings.json", &s);
        }
    }
}

/// the current review cycle: decisions and notes, never secrets
pub fn load_cycle() -> crate::review::Cycle {
    let mut c: crate::review::Cycle = read("review.json");
    if c.started.is_empty() {
        c.started = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    }
    c
}

pub fn save_cycle(c: &crate::review::Cycle) {
    if let Ok(s) = serde_json::to_string_pretty(c) {
        write("review.json", &s);
    }
}
