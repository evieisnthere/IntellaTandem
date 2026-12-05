//! The simulated console's hardware configuration, stored on the host.
//!
//! This describes the physical console being simulated (model, Bay B module,
//! firmware, AV cable) and the system settings stored in its flash (display,
//! sound, controller, network, date and time). It lives in the host's config
//! directory as `intella-tandem/console.toml`.
//!
//! `TANDEM_HOME=DIR` keeps everything (config, profiles, saves) under DIR
//! instead, for testing.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Model {
    /// Original 2003 Tandem, model IT-1000. No built-in networking.
    Tandem,
    /// 2006 Tandem Slim, model IT-2000. Ethernet built in.
    TandemSlim,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BayB {
    Empty,
    DvdDrive,
    Hdd,
    Network,
    Overdrive,
    MediaTv,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Firmware {
    Launch2003,
    Update2004,
    Horizon2006,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Signal {
    Composite,
    SVideo,
    Component,
    /// Clean digital output (not a 2003 cable; for people who want no filter).
    Digital,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    EnglishUk,
    EnglishUs,
}

/// How strongly the picture shows the TV: scanlines, vignette, cable artefacts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Crt {
    Off,
    Low,
    Standard,
    Strong,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Picture {
    /// 4:3 with black bars, like the TVs of the time.
    Standard,
    /// Stretched to fill a widescreen display.
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioOut {
    Stereo,
    ProLogic2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LcdMode {
    Overlay,
    Window,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetProfile {
    Dialup56k,
    Isdn,
    Dsl,
    Cable,
}

impl NetProfile {
    /// Name and speed as the Network Status screen shows them.
    pub fn label(self) -> &'static str {
        match self {
            NetProfile::Dialup56k => "56k dial-up",
            NetProfile::Isdn => "ISDN",
            NetProfile::Dsl => "DSL",
            NetProfile::Cable => "Cable",
        }
    }

    /// Real-world download throughput, in bytes per second.
    pub fn bytes_per_sec(self) -> f64 {
        match self {
            NetProfile::Dialup56k => 44_000.0 / 8.0,
            NetProfile::Isdn => 124_000.0 / 8.0,
            NetProfile::Dsl => 486_000.0 / 8.0,
            NetProfile::Cable => 1_860_000.0 / 8.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Console {
    // Hardware being simulated.
    pub model: Model,
    pub bay_b: BayB,
    pub firmware: Firmware,
    pub signal: Signal,
    // System settings.
    pub first_boot_done: bool,
    pub language: Language,
    pub clock_24h: bool,
    /// Minutes added to the host computer's clock.
    pub clock_offset_min: i32,
    pub crt: Crt,
    pub picture: Picture,
    /// 0..=10
    pub volume: u8,
    /// 0..=10
    pub ui_sounds: u8,
    pub audio_out: AudioOut,
    pub lcd: LcdMode,
    pub rumble: bool,
    /// Stick dead zone, percent.
    pub dead_zone: u8,
    /// Swap I and II (confirm on the right-hand button, as in Japan).
    pub swap_buttons: bool,
    pub net_profile: NetProfile,
    /// GitHub repositories the store reads games from (owner/name).
    pub store_repos: Vec<String>,
    /// Minutes of inactivity before the screensaver; 0 = never.
    pub screensaver_min: u8,
    /// Profile signed in automatically at power on.
    pub last_profile: Option<String>,
}

impl Default for Console {
    fn default() -> Self {
        Console {
            model: Model::Tandem,
            bay_b: BayB::Empty,
            firmware: Firmware::Horizon2006,
            signal: Signal::Component,
            first_boot_done: false,
            language: Language::EnglishUk,
            clock_24h: true,
            clock_offset_min: 0,
            crt: Crt::Standard,
            picture: Picture::Standard,
            volume: 8,
            ui_sounds: 7,
            audio_out: AudioOut::Stereo,
            lcd: LcdMode::Overlay,
            rumble: true,
            dead_zone: 20,
            swap_buttons: false,
            net_profile: NetProfile::Dsl,
            store_repos: vec!["evieisnthere/IntellaTandem".into()],
            screensaver_min: 10,
            last_profile: None,
        }
    }
}

/// Root folder for the console's files on the host (config and data).
pub fn home_override() -> Option<PathBuf> {
    std::env::var_os("TANDEM_HOME").map(PathBuf::from)
}

/// Where the console's settings live (console.toml, pcgames.toml).
pub fn config_dir() -> Option<PathBuf> {
    Console::path().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

pub fn data_dir() -> Option<PathBuf> {
    home_override()
        .map(|h| h.join("data"))
        .or_else(|| dirs::data_dir().map(|d| d.join("intella-tandem")))
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::Tandem => "Tandem",
            Model::TandemSlim => "Tandem Slim",
        }
    }
    pub fn number(self) -> &'static str {
        match self {
            Model::Tandem => "IT-1000",
            Model::TandemSlim => "IT-2000",
        }
    }
}

impl BayB {
    pub fn name(self) -> &'static str {
        match self {
            BayB::Empty => "Empty",
            BayB::DvdDrive => "DVD Drive module",
            BayB::Hdd => "HDD module (20 GB)",
            BayB::Network => "Network module",
            BayB::Overdrive => "Overdrive accelerator",
            BayB::MediaTv => "Media/TV module",
        }
    }
}

impl Firmware {
    pub fn version(self) -> &'static str {
        match self {
            Firmware::Launch2003 => "1.00",
            Firmware::Update2004 => "1.40",
            Firmware::Horizon2006 => "2.00 Horizon",
        }
    }
}

impl Signal {
    pub fn name(self) -> &'static str {
        match self {
            Signal::Composite => "Composite",
            Signal::SVideo => "S-Video",
            Signal::Component => "Component (480p)",
            Signal::Digital => "Digital (no filter)",
        }
    }
}

impl Console {
    /// Host time shifted by the console's clock offset.
    pub fn now(&self) -> chrono::DateTime<chrono::Local> {
        chrono::Local::now() + chrono::Duration::minutes(self.clock_offset_min as i64)
    }

    /// The time as the console shows it, e.g. "21:04" or "9:04 PM".
    pub fn time_string(&self, t: chrono::DateTime<chrono::Local>) -> String {
        use chrono::Timelike;
        if self.clock_24h {
            format!("{:02}:{:02}", t.hour(), t.minute())
        } else {
            let (pm, h) = t.hour12();
            format!("{h}:{:02} {}", t.minute(), if pm { "PM" } else { "AM" })
        }
    }

    /// The date as the console shows it: "Thu 3 Dec" (UK) or "Thu Dec 3" (US).
    pub fn date_string(&self, t: chrono::DateTime<chrono::Local>) -> String {
        use chrono::Datelike;
        let wd = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][t.weekday().num_days_from_monday() as usize];
        let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][t.month0() as usize];
        match self.language {
            Language::EnglishUk => format!("{wd} {} {mon}", t.day()),
            Language::EnglishUs => format!("{wd} {mon} {}", t.day()),
        }
    }

    /// Online access: the Slim's built-in Ethernet, or the Network module.
    pub fn has_network(&self) -> bool {
        self.model == Model::TandemSlim || self.bay_b == BayB::Network
    }

    /// Storage for installs and downloads, in megabytes, if any.
    pub fn storage_mb(&self) -> Option<u32> {
        match self.bay_b {
            BayB::Hdd => Some(20_000),
            BayB::Network => Some(2_000),
            _ => None,
        }
    }

    pub fn path() -> Option<PathBuf> {
        home_override()
            .map(|h| h.join("console.toml"))
            .or_else(|| dirs::config_dir().map(|d| d.join("intella-tandem").join("console.toml")))
    }

    pub fn load() -> Console {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = Self::path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(s) = toml::to_string_pretty(self) {
                let _ = std::fs::write(p, s);
            }
        }
    }
}
