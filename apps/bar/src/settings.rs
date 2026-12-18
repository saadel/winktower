//! User settings and saved history, as JSON under the platform data dir
//! (`~/Library/Application Support/Agent Tower` on macOS).
//!
//! Settings are read by the UI thread and the server thread, so they live in a global.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use tower_core::{HistoryEntry, devices::Notify};

/// What happens when a new permission request arrives. `OpenPanel` also covers a finished agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnRequest {
    /// Drop the panel open and focus it, so ⌘Y / ⌘N answer right away.
    OpenPanel,
    /// Post a notification with Allow / Deny buttons.
    #[default]
    Notify,
    /// Only the count next to the menu-bar icon.
    MenuBarOnly,
}

impl OnRequest {
    pub const ALL: [OnRequest; 3] = [OnRequest::OpenPanel, OnRequest::Notify, OnRequest::MenuBarOnly];

    pub fn label(self) -> &'static str {
        match self {
            OnRequest::OpenPanel => "Open panel",
            OnRequest::Notify => "Notify",
            OnRequest::MenuBarOnly => "Badge only",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            OnRequest::OpenPanel => "The panel drops open and takes focus, also when an agent finishes.",
            OnRequest::Notify => "A notification with Allow and Deny buttons.",
            OnRequest::MenuBarOnly => "Just the count next to the menu-bar icon.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Appearance::System => "System",
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
        }
    }

    /// `None` follows the system.
    pub fn dark(self) -> Option<bool> {
        match self {
            Appearance::System => None,
            Appearance::Light => Some(false),
            Appearance::Dark => Some(true),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on_request: OnRequest,
    /// What may open the panel or post a notification. The badge counts everything.
    pub alerts: Notify,
    pub sound: bool,
    pub appearance: Appearance,
    pub keep_history: bool,
    /// Global chord that opens the panel, as Rune parses it ("cmd+shift+y"). Empty: none.
    pub hotkey: Cow<'static, str>,
}

const DEFAULTS: Settings = Settings {
    on_request: OnRequest::Notify,
    alerts: Notify { requests: true, questions: true, finished: false },
    sound: true,
    appearance: Appearance::System,
    keep_history: true,
    hotkey: Cow::Borrowed("cmd+shift+y"),
};

impl Default for Settings {
    fn default() -> Self {
        DEFAULTS
    }
}

static SETTINGS: RwLock<Settings> = RwLock::new(DEFAULTS);

/// Disk writes are off in headless runs so snapshots never touch real settings.
static PERSIST: RwLock<bool> = RwLock::new(false);

pub fn get() -> Settings {
    SETTINGS.read().unwrap().clone()
}

/// Change settings and save them.
pub fn update(f: impl FnOnce(&mut Settings)) {
    let s = {
        let mut s = SETTINGS.write().unwrap();
        f(&mut s);
        s.clone()
    };
    if *PERSIST.read().unwrap() {
        write_json("settings.json", &s);
        if !s.keep_history {
            let _ = std::fs::remove_file(data_dir().join("history.json"));
        }
    }
}

/// Load settings from disk and turn on saving. Call once at startup (not headless).
pub fn load() {
    *PERSIST.write().unwrap() = true;
    if let Some(s) = read_json::<Settings>("settings.json") {
        *SETTINGS.write().unwrap() = s;
    }
}

pub fn load_history() -> Vec<HistoryEntry> {
    if !get().keep_history {
        return Vec::new();
    }
    read_json("history.json").unwrap_or_default()
}

pub fn save_history(entries: &[HistoryEntry]) {
    if *PERSIST.read().unwrap() && get().keep_history {
        write_json("history.json", &entries);
    }
}

/// Where settings and history live.
pub fn data_dir() -> PathBuf {
    tower_core::data_dir()
}

fn read_json<T: for<'de> Deserialize<'de>>(name: &str) -> Option<T> {
    let bytes = std::fs::read(data_dir().join(name)).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("winktower: ignoring unreadable {name}: {e}");
            None
        }
    }
}

/// Owner-only: history holds the commands agents asked to run.
fn write_json<T: Serialize + ?Sized>(name: &str, value: &T) {
    let bytes = serde_json::to_vec_pretty(value).unwrap_or_default();
    if let Err(e) = tower_core::devices::write_private(&data_dir().join(name), &bytes) {
        eprintln!("winktower: couldn't save {name}: {e}");
    }
}
