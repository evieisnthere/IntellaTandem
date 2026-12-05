//! The pages opened from the home screen: settings sections, profiles and
//! the saved data manager. Each is an XMB-style list; changes apply at once
//! and are written to the console's flash (console.toml) when chosen.

use std::path::PathBuf;

use tiny_skia::Pixmap;

use crate::art::{self, Art, Placeholder};
use crate::audio::Audio;
use crate::config::{AudioOut, BayB, Console, Crt, Firmware, Language, LcdMode, Model, NetProfile, Picture, Signal};
use crate::gfx::{self, Align, Rgba, Text, Weight, H, W};
use crate::input::Action;
use crate::profiles::{self, Profile, Save, AVATARS, COLOURS};
use crate::ui::{self, Dialog, DialogEvent, List, ListEvent, Osk, OskEvent, Row};

/// What a page asks the shell to do.
pub enum Effect {
    Notify(String, Option<Art>),
    /// Save this hardware configuration and power-cycle the console.
    PowerCycle(Console),
    RunSetup,
    SignIn(Profile),
    /// Console settings or profiles changed: refresh what the home screen shows.
    Refresh,
    /// Open the disc shelf over the home screen.
    OpenShelf,
    /// A game on the PC is starting, has the screen, or has ended.
    PcPhase(crate::pcscreen::Phase),
}

pub struct Ctx<'a> {
    pub console: &'a mut Console,
    pub profile: &'a mut Option<Profile>,
    pub audio: &'a Audio,
    /// Names of connected gamepads.
    pub pads: &'a [String],
    /// The controller as a game reads it.
    pub pad: crate::runtime::PadState,
    pub effects: Vec<Effect>,
}

#[derive(Clone, PartialEq)]
pub enum PageKind {
    Display,
    Sound,
    DateTime,
    Controller,
    Network,
    Repos,
    Hardware,
    General,
    Profiles,
    ProfileEdit(String),
    SavedData,
}

enum OskFor {
    NewProfile,
    Rename(String),
    AddRepo,
}

enum DialogFor {
    Info,
    Hardware(Console),
    RunSetup,
    Restore,
    DeleteProfile(String),
    SaveMenu { path: PathBuf, on_key: bool },
    DeleteSave(PathBuf),
    RemoveRepo(usize),
}

enum Modal {
    Osk(Osk, OskFor),
    Dialog(Dialog, DialogFor),
    TestCard(f32),
}

struct Page {
    kind: PageKind,
    list: List,
}

#[derive(Default)]
pub struct Pages {
    stack: Vec<Page>,
    modal: Option<Modal>,
    saves: Vec<Save>,
    key_saves: Vec<Save>,
}

const SIGNALS: [Signal; 4] = [Signal::Composite, Signal::SVideo, Signal::Component, Signal::Digital];
const CRTS: [Crt; 4] = [Crt::Off, Crt::Low, Crt::Standard, Crt::Strong];
const MODELS: [Model; 2] = [Model::Tandem, Model::TandemSlim];
const BAYS: [BayB; 6] = [BayB::Empty, BayB::DvdDrive, BayB::Hdd, BayB::Network, BayB::Overdrive, BayB::MediaTv];
const FIRMWARES: [Firmware; 3] = [Firmware::Launch2003, Firmware::Update2004, Firmware::Horizon2006];
const NETS: [NetProfile; 4] = [NetProfile::Dialup56k, NetProfile::Isdn, NetProfile::Dsl, NetProfile::Cable];
const SAVER: [u8; 5] = [0, 5, 10, 20, 30];
const LCDS: [LcdMode; 3] = [LcdMode::Overlay, LcdMode::Window, LcdMode::Off];

fn idx<T: PartialEq>(all: &[T], v: &T) -> usize {
    all.iter().position(|x| x == v).unwrap_or(0)
}

fn numbers(from: u8, to: u8, zero: Option<&str>) -> Vec<String> {
    (from..=to).map(|v| if v == 0 { zero.unwrap_or("0").to_string() } else { v.to_string() }).collect()
}

fn choice_owned(id: u32, label: &str, options: Vec<String>, current: usize) -> Row {
    let refs: Vec<&str> = options.iter().map(String::as_str).collect();
    Row::choice(id, label, &refs, current)
}

pub fn offset_label(min: i32) -> String {
    match min / 60 {
        0 => "Same as this computer".into(),
        1 => "+1 hour".into(),
        -1 => "-1 hour".into(),
        h if h > 0 => format!("+{h} hours"),
        h => format!("{h} hours"),
    }
}

impl PageKind {
    fn title(&self) -> &'static str {
        match self {
            PageKind::Display => "Display Settings",
            PageKind::Sound => "Sound Settings",
            PageKind::DateTime => "Date and Time",
            PageKind::Controller => "Controller Settings",
            PageKind::Network => "Network Settings",
            PageKind::Repos => "Store Repositories",
            PageKind::Hardware => "Hardware",
            PageKind::General => "System Settings",
            PageKind::Profiles => "Profiles",
            PageKind::ProfileEdit(_) => "Profile",
            PageKind::SavedData => "Saved Data",
        }
    }

    fn icon(&self) -> Placeholder {
        match self {
            PageKind::Display => Placeholder::Display,
            PageKind::Sound => Placeholder::Sound,
            PageKind::DateTime => Placeholder::Clock,
            PageKind::Controller => Placeholder::Pad,
            PageKind::Network | PageKind::Repos => Placeholder::Network { online: true },
            PageKind::Hardware => Placeholder::Hardware,
            PageKind::General => Placeholder::Settings,
            PageKind::Profiles | PageKind::ProfileEdit(_) => Placeholder::SystemInfo,
            PageKind::SavedData => Placeholder::SavedData,
        }
    }
}

impl Pages {
    pub fn is_open(&self) -> bool {
        !self.stack.is_empty()
    }

    /// True while typing on the on-screen keyboard.
    pub fn text_entry(&self) -> bool {
        matches!(self.modal, Some(Modal::Osk(..)))
    }

    pub fn open(&mut self, kind: PageKind, ctx: &mut Ctx) {
        let list = self.build(&kind, ctx);
        self.stack.push(Page { kind, list });
    }

    fn rebuild_top(&mut self, ctx: &mut Ctx) {
        if let Some(kind) = self.stack.last().map(|p| p.kind.clone()) {
            let fresh = self.build(&kind, ctx);
            let top = self.stack.last_mut().unwrap();
            top.list.set_rows(fresh.rows);
            top.list.icon = fresh.icon;
            top.list.title = fresh.title;
            top.list.note = fresh.note;
        }
    }

    fn build(&mut self, kind: &PageKind, ctx: &mut Ctx) -> List {
        let c = &*ctx.console;
        let icon = Some(art::placeholder(kind.icon()));
        let title = kind.title();
        match kind {
            PageKind::Display => List::new(title, icon, vec![
                Row::choice(1, "Video cable", &SIGNALS.map(|s| s.name()), idx(&SIGNALS, &c.signal)),
                Row::choice(2, "TV picture effect", &["Off", "Low", "Standard", "Strong"], idx(&CRTS, &c.crt)),
                Row::choice(3, "Screen size", &["4:3 (standard)", "Stretch to fill"], if c.picture == Picture::Standard { 0 } else { 1 }),
                Row::button(4, "Picture test", ""),
            ]).with_note("Changes show on the TV straight away."),
            PageKind::Sound => List::new(title, icon, vec![
                choice_owned(1, "Volume", numbers(0, 10, Some("Mute")), c.volume.min(10) as usize),
                choice_owned(2, "System sounds", numbers(0, 10, Some("Off")), c.ui_sounds.min(10) as usize),
                Row::choice(3, "Audio output", &["Stereo", "Dolby Pro Logic II"], if c.audio_out == AudioOut::Stereo { 0 } else { 1 }),
            ]),
            PageKind::DateTime => {
                let now = c.now();
                let offsets: Vec<String> = (-12..=12).map(|h| offset_label(h * 60)).collect();
                List::new(title, icon, vec![
                    Row::info("Date", &c.date_string(now)),
                    Row::info("Time", &c.time_string(now)),
                    Row::choice(1, "Clock", &["24-hour", "12-hour"], if c.clock_24h { 0 } else { 1 }),
                    choice_owned(2, "Adjust clock", offsets, (c.clock_offset_min / 60 + 12).clamp(0, 24) as usize),
                ]).with_note("The console follows this computer's clock.")
            }
            PageKind::Controller => {
                let pads = if ctx.pads.is_empty() { "Keyboard and mouse".to_string() } else { ctx.pads.join(", ") };
                List::new(title, icon, vec![
                    Row::info("Connected", &pads),
                    Row::choice(1, "Buttons", &["I confirms (standard)", "II confirms"], c.swap_buttons as usize),
                    Row::choice(2, "Vibration", &["On", "Off"], if c.rumble { 0 } else { 1 }),
                    choice_owned(3, "Stick dead zone", (2..=8).map(|v| format!("{}%", v * 5)).collect(),
                                 ((c.dead_zone / 5).clamp(2, 8) - 2) as usize),
                    Row::choice(4, "Controller LCD", &["On the TV", "In its own window", "Off"], idx(&LCDS, &c.lcd)),
                    Row::button(5, "Keyboard and mouse", ""),
                ]).with_note("Vibration and the LCD are used by games.")
            }
            PageKind::Network => {
                let hw = if c.model == Model::TandemSlim {
                    "Built-in Ethernet"
                } else if c.bay_b == BayB::Network {
                    "Network module"
                } else {
                    "None"
                };
                let on = c.has_network();
                let mut rows = vec![
                    Row::info("Hardware", hw),
                    Row::choice(1, "Connection", &["56k dial-up", "ISDN (128k)", "DSL (512k)", "Cable (2 Mbit)"], idx(&NETS, &c.net_profile)),
                    Row::button(2, "Store repositories", &c.store_repos.len().to_string()),
                    Row::button(3, "Test connection", ""),
                ];
                if !on {
                    for r in rows.iter_mut().skip(1) {
                        r.enabled = r.id == 2;
                    }
                }
                let l = List::new(title, icon, rows);
                if on { l } else { l.with_note("Fit the Network module in Bay B, or use a Tandem Slim.") }
            }
            PageKind::Repos => {
                let mut rows: Vec<Row> = c.store_repos.iter().enumerate()
                    .map(|(i, r)| Row::button(100 + i as u32, r, "github.com"))
                    .collect();
                rows.push(Row::button(1, "Add repository…", ""));
                List::new(title, icon, rows).with_note("The store lists games from each repository's store/ folder.")
            }
            PageKind::Hardware => List::new(title, icon, vec![
                Row::choice(1, "Console", &["Tandem (IT-1000)", "Tandem Slim (IT-2000)"], idx(&MODELS, &c.model)),
                Row::choice(2, "Bay B module", &BAYS.map(|b| b.name()), idx(&BAYS, &c.bay_b)),
                Row::choice(3, "Firmware", &["1.00 (2003)", "1.40 (2004)", "2.00 Horizon (2006)"], idx(&FIRMWARES, &c.firmware)),
            ]).with_note("Changing hardware powers the console off and on again."),
            PageKind::General => List::new(title, icon, vec![
                Row::choice(1, "Language", &["English (UK)", "English (US)"], if c.language == Language::EnglishUk { 0 } else { 1 }),
                Row::choice(2, "Screensaver", &["Off", "After 5 minutes", "After 10 minutes", "After 20 minutes", "After 30 minutes"],
                            idx(&SAVER, &c.screensaver_min)),
                Row::button(3, "Run first-time setup", ""),
                Row::button(4, "Restore default settings", ""),
            ]),
            PageKind::Profiles => {
                let current = ctx.profile.as_ref().map(|p| p.id.clone());
                let mut rows: Vec<Row> = Profile::list().iter().enumerate()
                    .map(|(i, p)| Row::button(100 + i as u32, &p.name,
                                              if Some(&p.id) == current.as_ref() { "Signed in" } else { "" }))
                    .collect();
                rows.push(Row::button(1, "New profile…", ""));
                let icon = ctx.profile.as_ref().map(|p| art::avatar(p.avatar, p.colour_rgb())).or(icon);
                List::new(title, icon, rows)
            }
            PageKind::ProfileEdit(id) => {
                let Some(p) = Profile::list().into_iter().find(|p| &p.id == id) else {
                    return List::new(title, icon, vec![Row::info("Profile", "Not found")]);
                };
                let signed_in = ctx.profile.as_ref().is_some_and(|c| c.id == p.id);
                let mut rows = vec![
                    if signed_in { Row::info("Signed in", "Yes") } else { Row::button(1, "Sign in", "") },
                    Row::button(2, "Name", &p.name),
                    Row::choice(3, "Avatar", &AVATARS, p.avatar as usize % AVATARS.len()),
                    Row::choice(4, "Colour", &COLOURS.map(|c| c.0), p.colour as usize % COLOURS.len()),
                    Row::info("Created", &p.created),
                    Row::info("Play time", &format!("{} h {:02} min", p.play_minutes / 60, p.play_minutes % 60)),
                    Row::button(5, "Delete profile", ""),
                ];
                if signed_in {
                    rows.last_mut().unwrap().enabled = false;
                }
                List::new(&p.name, Some(art::avatar(p.avatar, p.colour_rgb())), rows)
            }
            PageKind::SavedData => {
                let Some(p) = ctx.profile.clone() else {
                    return List::new(title, icon, vec![Row::info("Profile", "Not signed in")]);
                };
                let dir = p.saves_dir().unwrap_or_default();
                self.saves = profiles::list_saves(&dir);
                let used = profiles::dir_size(&dir);
                let key = profiles::intella_key();
                self.key_saves = key.as_ref().map(|k| profiles::list_saves(&k.join(&p.id))).unwrap_or_default();
                let storage = if c.bay_b == BayB::Hdd {
                    format!("HDD module · {} used", profiles::human_size(used))
                } else {
                    format!("Internal flash · {} of 16 MB", profiles::human_size(used))
                };
                let key_line = match &key {
                    Some(k) => format!("{} of 64 MB", profiles::human_size(profiles::dir_size(k))),
                    None => "Not inserted".into(),
                };
                let mut rows = vec![Row::info("Storage", &storage), Row::info("Intella Key", &key_line)];
                if self.saves.is_empty() {
                    rows.push(Row::info(&format!("No saved data for {}", p.name), ""));
                }
                for (i, s) in self.saves.iter().enumerate() {
                    rows.push(Row::button(100 + i as u32, &s.title, &profiles::human_size(s.bytes)));
                }
                if !self.key_saves.is_empty() {
                    rows.push(Row::info("On the Intella Key", ""));
                    for (i, s) in self.key_saves.iter().enumerate() {
                        rows.push(Row::button(500 + i as u32, &s.title, &profiles::human_size(s.bytes)));
                    }
                }
                List::new(title, icon, rows)
            }
        }
    }

    /// Apply option `i` of row `id` on the current page (preview or choice).
    fn set(&mut self, id: u32, i: usize, ctx: &mut Ctx) {
        let Some(kind) = self.stack.last().map(|p| p.kind.clone()) else { return };
        let c = &mut *ctx.console;
        match (kind, id) {
            (PageKind::Display, 1) => c.signal = SIGNALS[i],
            (PageKind::Display, 2) => c.crt = CRTS[i],
            (PageKind::Display, 3) => c.picture = if i == 0 { Picture::Standard } else { Picture::Stretch },
            (PageKind::Sound, 1) => c.volume = i as u8,
            (PageKind::Sound, 2) => c.ui_sounds = i as u8,
            (PageKind::Sound, 3) => c.audio_out = if i == 0 { AudioOut::Stereo } else { AudioOut::ProLogic2 },
            (PageKind::DateTime, 1) => c.clock_24h = i == 0,
            (PageKind::DateTime, 2) => c.clock_offset_min = (i as i32 - 12) * 60,
            (PageKind::Controller, 1) => c.swap_buttons = i == 1,
            (PageKind::Controller, 2) => c.rumble = i == 0,
            (PageKind::Controller, 3) => c.dead_zone = (i as u8 + 2) * 5,
            (PageKind::Controller, 4) => c.lcd = LCDS[i],
            (PageKind::Network, 1) => c.net_profile = NETS[i],
            (PageKind::General, 1) => c.language = if i == 0 { Language::EnglishUk } else { Language::EnglishUs },
            (PageKind::General, 2) => c.screensaver_min = SAVER[i],
            (PageKind::ProfileEdit(pid), 3 | 4) => {
                // Preview the avatar and colour on the page's icon.
                if let Some(mut p) = Profile::list().into_iter().find(|p| p.id == pid) {
                    if id == 3 { p.avatar = i as u8 } else { p.colour = i as u8 }
                    if let Some(top) = self.stack.last_mut() {
                        top.list.icon = Some(art::avatar(p.avatar, p.colour_rgb()));
                    }
                }
            }
            _ => {}
        }
    }

    fn chosen(&mut self, id: u32, i: usize, ctx: &mut Ctx) {
        let Some(kind) = self.stack.last().map(|p| p.kind.clone()) else { return };
        match &kind {
            PageKind::Hardware => {
                let mut next = ctx.console.clone();
                match id {
                    1 => next.model = MODELS[i],
                    2 => next.bay_b = BAYS[i],
                    _ => next.firmware = FIRMWARES[i],
                }
                if next.model == ctx.console.model && next.bay_b == ctx.console.bay_b && next.firmware == ctx.console.firmware {
                    return;
                }
                let mut lines = vec!["The console will power off so the hardware can be changed,", "then start up again."];
                if next.firmware < Firmware::Horizon2006 {
                    lines.push("(The 2003 launch menu is not built yet: Horizon is shown.)");
                }
                self.modal = Some(Modal::Dialog(
                    Dialog::new("Change hardware?", &lines, &["Power off", "Cancel"]).default_last(),
                    DialogFor::Hardware(next),
                ));
                return;
            }
            PageKind::ProfileEdit(pid) => {
                if let Some(mut p) = Profile::list().into_iter().find(|p| &p.id == pid) {
                    if id == 3 { p.avatar = i as u8 } else { p.colour = i as u8 }
                    p.save();
                    if ctx.profile.as_ref().is_some_and(|c| c.id == p.id) {
                        *ctx.profile = Some(p);
                    }
                    ctx.effects.push(Effect::Refresh);
                }
                return;
            }
            _ => {}
        }
        self.set(id, i, ctx);
        ctx.console.save();
        ctx.effects.push(Effect::Refresh);
        if kind == PageKind::DateTime {
            self.rebuild_top(ctx);
        }
    }

    fn cancelled(&mut self, id: u32, current: usize, ctx: &mut Ctx) {
        let hardware = self.stack.last().is_some_and(|p| p.kind == PageKind::Hardware);
        if !hardware {
            self.set(id, current, ctx);
        }
    }

    fn pressed(&mut self, id: u32, ctx: &mut Ctx) {
        let Some(kind) = self.stack.last().map(|p| p.kind.clone()) else { return };
        match (&kind, id) {
            (PageKind::Display, 4) => self.modal = Some(Modal::TestCard(0.0)),
            (PageKind::Controller, 5) => {
                self.modal = Some(Modal::Dialog(Dialog::new("Keyboard and mouse", &[
                    "Arrows or WASD: move      Enter or Space: I (confirm)",
                    "Esc or Backspace: II (back)      Tab: Start",
                    "Home or F1: quick menu      F10: simulator menu",
                    "Mouse: click to select, right click to go back,",
                    "wheel to scroll (Shift + wheel: categories).",
                ], &["OK"]), DialogFor::Info));
            }
            (PageKind::Network, 2) => self.open(PageKind::Repos, ctx),
            (PageKind::Network, 3) => {
                let (name, down, ping) = match ctx.console.net_profile {
                    NetProfile::Dialup56k => ("56k dial-up", "44.0 kbit/s", "182 ms"),
                    NetProfile::Isdn => ("ISDN", "124 kbit/s", "64 ms"),
                    NetProfile::Dsl => ("DSL", "486 kbit/s", "41 ms"),
                    NetProfile::Cable => ("Cable", "1.86 Mbit/s", "28 ms"),
                };
                let l1 = format!("Connection: {name}");
                let l2 = format!("Download: {down}      Latency: {ping}");
                self.modal = Some(Modal::Dialog(Dialog::new("Connection test", &[
                    &l1, &l2, "Intella Online: reachable (simulated)",
                ], &["OK"]), DialogFor::Info));
            }
            (PageKind::Repos, 1) => self.modal = Some(Modal::Osk(Osk::new("Add repository (owner/name)", "", 60), OskFor::AddRepo)),
            (PageKind::Repos, n) if n >= 100 => {
                let i = (n - 100) as usize;
                let line = format!("Stop listing games from {}?", ctx.console.store_repos.get(i).cloned().unwrap_or_default());
                self.modal = Some(Modal::Dialog(Dialog::new("Remove repository", &[&line], &["Remove", "Cancel"]).default_last(),
                                                DialogFor::RemoveRepo(i)));
            }
            (PageKind::General, 3) => {
                self.modal = Some(Modal::Dialog(Dialog::new("Run first-time setup?", &[
                    "Choose the language, video cable, clock and a profile again.",
                    "Your profiles and saved data are kept.",
                ], &["Start setup", "Cancel"]).default_last(), DialogFor::RunSetup));
            }
            (PageKind::General, 4) => {
                self.modal = Some(Modal::Dialog(Dialog::new("Restore default settings?", &[
                    "Display, sound, controller, network and clock settings return to",
                    "their defaults. Hardware, profiles and saved data are kept.",
                ], &["Restore", "Cancel"]).default_last(), DialogFor::Restore));
            }
            (PageKind::Profiles, 1) => self.modal = Some(Modal::Osk(Osk::new("New profile name", "", 16), OskFor::NewProfile)),
            (PageKind::Profiles, n) if n >= 100 => {
                if let Some(p) = Profile::list().get((n - 100) as usize) {
                    self.open(PageKind::ProfileEdit(p.id.clone()), ctx);
                }
            }
            (PageKind::ProfileEdit(pid), 1) => {
                if let Some(p) = Profile::list().into_iter().find(|p| &p.id == pid) {
                    ctx.effects.push(Effect::SignIn(p));
                }
            }
            (PageKind::ProfileEdit(pid), 2) => {
                let name = Profile::list().into_iter().find(|p| &p.id == pid).map(|p| p.name).unwrap_or_default();
                self.modal = Some(Modal::Osk(Osk::new("Profile name", &name, 16), OskFor::Rename(pid.clone())));
            }
            (PageKind::ProfileEdit(pid), 5) => {
                let name = Profile::list().into_iter().find(|p| &p.id == pid).map(|p| p.name).unwrap_or_default();
                let line = format!("{name} and all of their saved data will be deleted.");
                self.modal = Some(Modal::Dialog(Dialog::new("Delete profile?", &[&line, "This cannot be undone."],
                                                            &["Delete", "Cancel"]).default_last(),
                                                DialogFor::DeleteProfile(pid.clone())));
            }
            (PageKind::SavedData, n) if n >= 100 => {
                let on_key = n >= 500;
                let list = if on_key { &self.key_saves } else { &self.saves };
                let Some(s) = list.get((n - if on_key { 500 } else { 100 }) as usize) else { return };
                let l1 = format!("{} · {}", profiles::human_size(s.bytes), s.modified);
                let key_in = profiles::intella_key().is_some();
                let buttons: &[&str] = match (on_key, key_in) {
                    (true, _) => &["Copy to console", "Delete", "Cancel"],
                    (false, true) => &["Copy to Key", "Delete", "Cancel"],
                    (false, false) => &["Delete", "Cancel"],
                };
                self.modal = Some(Modal::Dialog(Dialog::new(&s.title, &[&l1], buttons).default_last(),
                                                DialogFor::SaveMenu { path: s.path.clone(), on_key }));
            }
            _ => {}
        }
    }

    fn dialog_result(&mut self, purpose: DialogFor, choice: Option<usize>, ctx: &mut Ctx) {
        match purpose {
            DialogFor::Info => {}
            DialogFor::Hardware(next) => {
                if choice == Some(0) {
                    ctx.effects.push(Effect::PowerCycle(next));
                } else {
                    self.rebuild_top(ctx);
                }
            }
            DialogFor::RunSetup => {
                if choice == Some(0) {
                    ctx.effects.push(Effect::RunSetup);
                }
            }
            DialogFor::Restore => {
                if choice == Some(0) {
                    let d = Console::default();
                    let c = &mut *ctx.console;
                    *c = Console {
                        model: c.model,
                        bay_b: c.bay_b,
                        firmware: c.firmware,
                        first_boot_done: c.first_boot_done,
                        last_profile: c.last_profile.clone(),
                        ..d
                    };
                    c.save();
                    ctx.effects.push(Effect::Refresh);
                    ctx.effects.push(Effect::Notify("Default settings restored".into(), Some(art::placeholder(Placeholder::Settings))));
                    self.rebuild_top(ctx);
                }
            }
            DialogFor::DeleteProfile(id) => {
                if choice == Some(0) {
                    if let Some(p) = Profile::list().into_iter().find(|p| p.id == id) {
                        p.delete();
                        ctx.effects.push(Effect::Notify(format!("Deleted {}", p.name), None));
                        ctx.effects.push(Effect::Refresh);
                    }
                    self.stack.pop();
                    self.rebuild_top(ctx);
                }
            }
            DialogFor::RemoveRepo(i) => {
                if choice == Some(0) && i < ctx.console.store_repos.len() {
                    ctx.console.store_repos.remove(i);
                    ctx.console.save();
                    self.rebuild_top(ctx);
                }
            }
            DialogFor::SaveMenu { path, on_key } => {
                let key_in = profiles::intella_key().is_some();
                let action = match (choice, on_key || key_in) {
                    (Some(0), true) => "copy",
                    (Some(1), true) | (Some(0), false) => "delete",
                    _ => "",
                };
                let title = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if action == "copy" {
                    let Some(p) = ctx.profile.clone() else { return };
                    let target = if on_key {
                        p.saves_dir().map(|d| d.join(&title))
                    } else {
                        profiles::intella_key().map(|k| k.join(&p.id).join(&title))
                    };
                    let ok = target.is_some_and(|t| profiles::copy_dir(&path, &t).is_ok());
                    let msg = match (ok, on_key) {
                        (true, true) => "Copied to the console",
                        (true, false) => "Copied to the Intella Key",
                        (false, _) => "Could not copy the saved data",
                    };
                    ctx.effects.push(Effect::Notify(msg.into(), Some(art::placeholder(Placeholder::SavedData))));
                    self.rebuild_top(ctx);
                } else if action == "delete" {
                    self.modal = Some(Modal::Dialog(
                        Dialog::new("Delete saved data?", &["This cannot be undone."], &["Delete", "Cancel"]).default_last(),
                        DialogFor::DeleteSave(path),
                    ));
                }
            }
            DialogFor::DeleteSave(path) => {
                if choice == Some(0) {
                    let _ = std::fs::remove_dir_all(&path);
                    ctx.effects.push(Effect::Notify("Saved data deleted".into(), None));
                    self.rebuild_top(ctx);
                }
            }
        }
    }

    fn osk_result(&mut self, purpose: OskFor, text: String, ctx: &mut Ctx) {
        match purpose {
            OskFor::NewProfile => {
                let n = Profile::list().len() as u8;
                let p = Profile::create(&text, n % 8, n % 8);
                ctx.effects.push(Effect::Notify(format!("Created {}", p.name), Some(art::avatar(p.avatar, p.colour_rgb()))));
                ctx.effects.push(Effect::Refresh);
                self.rebuild_top(ctx);
            }
            OskFor::Rename(id) => {
                if let Some(mut p) = Profile::list().into_iter().find(|p| p.id == id) {
                    p.name = text;
                    p.save();
                    if ctx.profile.as_ref().is_some_and(|c| c.id == p.id) {
                        *ctx.profile = Some(p);
                    }
                    ctx.effects.push(Effect::Refresh);
                    self.rebuild_top(ctx);
                }
            }
            OskFor::AddRepo => {
                let t = text.trim().trim_start_matches("https://github.com/").trim_end_matches('/').to_string();
                let valid = t.split('/').count() == 2 && t.split('/').all(|s| !s.is_empty());
                if valid {
                    if !ctx.console.store_repos.contains(&t) {
                        ctx.console.store_repos.push(t);
                        ctx.console.save();
                    }
                    self.rebuild_top(ctx);
                } else {
                    self.modal = Some(Modal::Dialog(Dialog::new("Not a repository",
                        &["Enter a GitHub repository as owner/name,", "for example evieisnthere/IntellaTandem."], &["OK"]),
                        DialogFor::Info));
                }
            }
        }
    }

    pub fn handle(&mut self, a: Action, ctx: &mut Ctx) {
        let audio = ctx.audio;
        if let Some(modal) = &mut self.modal {
            match modal {
                Modal::Osk(osk, _) => {
                    if let Some(ev) = osk.handle(a, audio) {
                        let Some(Modal::Osk(_, purpose)) = self.modal.take() else { return };
                        if let OskEvent::Done(t) = ev {
                            self.osk_result(purpose, t, ctx);
                        }
                    }
                }
                Modal::Dialog(d, _) => {
                    if let Some(ev) = d.handle(a, audio) {
                        let Some(Modal::Dialog(_, purpose)) = self.modal.take() else { return };
                        let choice = match ev {
                            DialogEvent::Chose(i) => Some(i),
                            DialogEvent::Cancel => None,
                        };
                        self.dialog_result(purpose, choice, ctx);
                    }
                }
                Modal::TestCard(_) => {
                    if matches!(a, Action::Back | Action::Confirm | Action::Click(..)) {
                        self.modal = None;
                        ui::close_sound(audio);
                    }
                }
            }
            return;
        }
        let Some(top) = self.stack.last_mut() else { return };
        match top.list.handle(a, audio) {
            Some(ListEvent::Back) => {
                self.stack.pop();
                self.rebuild_top(ctx);
            }
            Some(ListEvent::Pressed(id)) => self.pressed(id, ctx),
            Some(ListEvent::Preview(id, i)) => self.set(id, i, ctx),
            Some(ListEvent::Chosen(id, i)) => self.chosen(id, i, ctx),
            Some(ListEvent::Cancelled(id, cur)) => self.cancelled(id, cur, ctx),
            None => {}
        }
    }

    pub fn tick(&mut self, dt: f32) {
        if let Some(top) = self.stack.last_mut() {
            top.list.tick(dt);
        }
        match &mut self.modal {
            Some(Modal::Osk(o, _)) => o.tick(dt),
            Some(Modal::Dialog(d, _)) => d.tick(dt),
            Some(Modal::TestCard(t)) => *t += dt,
            None => {}
        }
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        if let Some(Modal::TestCard(_)) = &self.modal {
            test_card(pix, text);
            return;
        }
        let typing = matches!(self.modal, Some(Modal::Osk(..)));
        if let Some(top) = self.stack.last().filter(|_| !typing) {
            top.list.draw(pix, text);
            let picking = top.list.picker_open();
            let hints: &[(&str, &str)] = if picking { &[("I", "Choose"), ("II", "Cancel")] } else { &[("I", "Select"), ("II", "Back")] };
            if self.modal.is_none() {
                ui::hints_at(pix, text, hints, 1.0);
            }
        }
        match &self.modal {
            Some(Modal::Osk(o, _)) => o.draw(pix, text),
            Some(Modal::Dialog(d, _)) => d.draw(pix, text),
            _ => {}
        }
    }
}

/// A TV test card for checking the picture: colour bars, a circle for the
/// shape, a fine grid for sharpness and corner marks for overscan.
pub fn test_card(pix: &mut Pixmap, text: &mut Text) {
    let (w, h) = (W as f32, H as f32);
    pix.fill(tiny_skia::Color::from_rgba8(60, 60, 60, 255));
    for x in (0..W).step_by(40) {
        gfx::line(pix, x as f32 + 0.5, 0.0, x as f32 + 0.5, h, Rgba(255, 255, 255, 60), 1.0);
    }
    for y in (0..H).step_by(40) {
        gfx::line(pix, 0.0, y as f32 + 0.5, w, y as f32 + 0.5, Rgba(255, 255, 255, 60), 1.0);
    }
    let bars = [
        Rgba(192, 192, 192, 255), Rgba(192, 192, 0, 255), Rgba(0, 192, 192, 255), Rgba(0, 192, 0, 255),
        Rgba(192, 0, 192, 255), Rgba(192, 0, 0, 255), Rgba(0, 0, 192, 255),
    ];
    let bw = 400.0 / bars.len() as f32;
    for (i, c) in bars.iter().enumerate() {
        gfx::fill_rect(pix, 120.0 + i as f32 * bw, 150.0, bw + 0.5, 110.0, *c);
    }
    for i in 0..8 {
        let v = (i * 255 / 7) as u8;
        gfx::fill_rect(pix, 120.0 + i as f32 * 50.0, 260.0, 50.5, 36.0, Rgba(v, v, v, 255));
    }
    // fine lines for sharpness (they blur on composite)
    for i in 0..40 {
        let x = 120.0 + i as f32 * 2.0;
        gfx::fill_rect(pix, x, 296.0, 1.0, 34.0, Rgba(255, 255, 255, 255));
        gfx::fill_rect(pix, x + 1.0, 296.0, 1.0, 34.0, Rgba(0, 0, 0, 255));
    }
    gfx::fill_rect(pix, 200.0, 296.0, 320.0, 34.0, Rgba(20, 20, 20, 255));
    text.draw(pix, Weight::SemiBold, "INTELLA TANDEM", 14.0, 360.0, 318.0, Rgba::WHITE, Align::Center);
    if let Some(c) = gfx::circle(w / 2.0, h / 2.0, 200.0) {
        gfx::stroke_path(pix, &c, Rgba::WHITE, 2.0);
    }
    // corner marks: should be visible on a correctly set-up TV
    for (x, y, dx, dy) in [(8.0, 8.0, 1.0, 1.0), (w - 8.0, 8.0, -1.0, 1.0), (8.0, h - 8.0, 1.0, -1.0), (w - 8.0, h - 8.0, -1.0, -1.0)] {
        gfx::line(pix, x, y, x + 30.0 * dx, y, Rgba::WHITE, 2.0);
        gfx::line(pix, x, y, x, y + 30.0 * dy, Rgba::WHITE, 2.0);
    }
    gfx::fill_rect(pix, 170.0, 360.0, 300.0, 52.0, Rgba(0, 0, 0, 200));
    text.draw(pix, Weight::Regular, "You should see all four corner marks", 13.0, w / 2.0, 382.0, Rgba::WHITE, Align::Center);
    text.draw(pix, Weight::Regular, "and a round circle.   I / II to close", 13.0, w / 2.0, 401.0, Rgba(200, 200, 200, 255), Align::Center);
}
