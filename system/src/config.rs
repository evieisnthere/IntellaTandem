//! The simulated console's hardware configuration, stored on the host.
//!
//! This describes the physical console being simulated (model, Bay B module,
//! firmware, AV cable). It lives in the host's config directory as
//! `intella-tandem/console.toml` and is changed from the host settings, not
//! from inside the console.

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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Console {
    pub model: Model,
    pub bay_b: BayB,
    pub firmware: Firmware,
    pub signal: Signal,
    pub first_boot_done: bool,
}

impl Default for Console {
    fn default() -> Self {
        Console {
            model: Model::Tandem,
            bay_b: BayB::Empty,
            firmware: Firmware::Horizon2006,
            signal: Signal::Component,
            first_boot_done: false,
        }
    }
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
        dirs::config_dir().map(|d| d.join("intella-tandem").join("console.toml"))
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
