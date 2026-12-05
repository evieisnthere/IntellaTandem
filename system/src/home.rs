//! The Horizon home screen (firmware 2.00, 2006): a horizontal bar of
//! category names with a vertical list of art tiles under the focused one,
//! over a background that follows the time of day and takes a tint from the
//! focused tile's art.

use chrono::Timelike;
use tiny_skia::{GradientStop, LinearGradient, Paint, PathBuilder, Pixmap, Point, Rect, SpreadMode, Transform};

use crate::art::{self, Art, Placeholder};
use crate::audio::Audio;
use crate::cdaudio::CdPlayer;
use crate::cdscreen::{mmss, CdScreen};
use crate::drive::{BayA, Disc, Source};
use crate::dvd::DvdScreen;
use crate::pages::{Ctx, PageKind, Pages};
use crate::profiles::Profile;
use crate::audio::{Tone, SCALE};
use crate::config::{BayB, Console};
use crate::gfx::{self, darken, fill_rounded, Align, Rgba, Text, Weight, H, W};
use crate::input::Action;
use crate::runtime::conduit::Medium;
use crate::store::{self, DlState, Download, Installed};
use crate::storescreen::StoreScreen;

/// Left edge of the tile column, and of the focused category's label.
const LEFT: f32 = 120.0;
/// Baseline of the category labels.
const BAR_Y: f32 = 132.0;
/// Top of the focused tile.
const SEL_TOP: f32 = 160.0;
/// Items scrolled past stack upwards from here, above the bar.
const ABOVE_BOTTOM: f32 = 96.0;
const LABEL_GAP: f32 = 30.0;
const FOCUS_LABEL: f32 = 26.0;
const REST_LABEL: f32 = 16.0;

#[derive(Clone)]
pub struct Panel {
    pub title: String,
    pub rows: Vec<(String, String)>,
    pub note: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum AppKind {
    Cd,
    Dvd,
    Game,
    Store,
    /// The computer's own games (Steam, Minecraft...).
    PcLibrary,
    /// Copy the game disc in Bay A to the HDD.
    InstallDisc,
    /// A game installed on the Bay B drive (index into Home::installed).
    Installed(usize),
}

/// A full-screen application opened from the menu.
enum App {
    Cd(CdScreen),
    Dvd(Box<DvdScreen>),
    Game(Box<crate::gamescreen::GameScreen>),
    Store(Box<StoreScreen>),
    Pc(Box<crate::pcscreen::PcScreen>),
}

#[derive(Clone)]
enum Act {
    /// Open the disc shelf to put a disc in Bay A.
    Shelf,
    Panel(Panel),
    Open(PageKind),
    App(AppKind),
    /// Not possible on this hardware or with nothing inserted; the reason is shown.
    Unavailable(String),
}

struct Item {
    title: String,
    sub: String,
    art: Art,
    act: Act,
    /// Animated top edge and focus amount (0..1).
    y: f32,
    f: f32,
}

struct Category {
    name: &'static str,
    items: Vec<Item>,
    sel: usize,
    /// Label widths at focused and resting sizes.
    widths: (f32, f32),
    /// Animated label x and focus amount.
    x: f32,
    f: f32,
}

pub struct Home {
    cats: Vec<Category>,
    cat: usize,
    cat_vis: f32,
    time: f32,
    fade_in: f32,
    tint: [f32; 3],
    tint_amount: f32,
    panel: Option<(Panel, f32)>,
    toast: Option<(String, f32)>,
    fake_hour: Option<f32>,
    pages: Pages,
    /// The signed-in profile's avatar, for the status bar.
    avatar: Option<Art>,
    /// 0 = home menu showing, 1 = a page covers it.
    page_vis: f32,
    bay: BayA,
    source: Option<Source>,
    /// The audio CD in Bay A; keeps playing when its screen is closed.
    cd: Option<CdPlayer>,
    app: Option<App>,
    /// Games on the Bay B drive, with their tiles.
    installed: Vec<Installed>,
    installed_art: Vec<Option<Pixmap>>,
    /// Store downloads; they run while the menu or store is showing.
    downloads: Vec<Download>,
}

/// What `build` needs to know beyond the console and disc.
struct Extra<'a> {
    installed: &'a [Installed],
    art: &'a [Option<Pixmap>],
    downloads: &'a [Download],
}

fn rows(r: &[(&str, &str)]) -> Vec<(String, String)> {
    r.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn build(console: &Console, profile: Option<&Profile>, bay: &BayA, x: &Extra) -> Vec<(&'static str, Vec<Item>)> {
    let item = |title: &str, sub: String, art: Art, act: Act| Item {
        title: title.into(),
        sub,
        art,
        act,
        y: 0.0,
        f: 0.0,
    };
    let ph = art::placeholder;
    let storage = console.storage_mb();
    let need_storage = "Requires an HDD or Network module in Bay B".to_string();
    let online = console.has_network();

    let un = |s: &str| Act::Unavailable(s.into());
    let bay_a = match bay {
        BayA::NoDrive => item("Bay A", "No disc · open the shelf".into(), ph(Placeholder::NoDisc), Act::Shelf),
        BayA::NoAccess(e) => item("Bay A", e.clone(), ph(Placeholder::NoDrive),
                                  un("The drive can't be read: check you're in the 'cdrom' group")),
        BayA::Empty => item("Bay A", "No disc · open the shelf".into(), ph(Placeholder::NoDisc), Act::Shelf),
        BayA::TrayOpen => item("Bay A", "Tray open · pick a disc".into(), ph(Placeholder::NoDisc), Act::Shelf),
        BayA::Reading => item("Bay A", "Reading disc…".into(), ph(Placeholder::Busy), un("Reading the disc…")),
        BayA::Loaded(Disc::Audio { tracks }) => item("Bay A", format!("Audio CD · {} tracks", tracks.len()),
                                                     ph(Placeholder::EmptyCd), Act::App(AppKind::Cd)),
        BayA::Loaded(Disc::Game { manifest, .. }) => item(&manifest.title,
            [manifest.publisher.as_str(), &if manifest.year > 0 { manifest.year.to_string() } else { String::new() }]
                .iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · "),
            ph(Placeholder::DataDisc), Act::App(AppKind::Game)),
        BayA::Loaded(Disc::DvdVideo { label }) => item("Bay A", format!("DVD Video · {label}"), ph(Placeholder::DataDisc),
                                                       Act::App(AppKind::Dvd)),
        BayA::Loaded(Disc::Data { label }) => item("Bay A", format!("{label} · not a Tandem disc"), ph(Placeholder::DataDisc),
                                                   un("This disc isn't a Tandem game")),
    };
    let audio_cd = match bay {
        BayA::Loaded(Disc::Audio { tracks }) => Some(tracks),
        _ => None,
    };
    let dvd = matches!(bay, BayA::Loaded(Disc::DvdVideo { .. }));

    let mut games = vec![bay_a];
    if let (BayA::Loaded(Disc::Game { manifest: m, .. }), Some(Medium::Hdd)) = (bay, store::drive(console)) {
        let have = x.installed.iter().find(|g| g.entry.id == m.id && !m.id.is_empty());
        let copying = x.downloads.iter().find(|d| d.entry.id == m.id && matches!(d.state, DlState::Downloading | DlState::Installing));
        if m.flag == "both" && have.is_none_or(|g| g.entry.version != m.version) {
            let sub = match copying {
                Some(d) => format!("Copying · {:.0}%", d.progress() * 100.0),
                None => "Copies the disc for faster loading".into(),
            };
            games.push(item(&format!("Install {} to HDD", m.title), sub, ph(Placeholder::InstalledGames),
                            if copying.is_some() { un("Copying the disc to the HDD…") } else { Act::App(AppKind::InstallDisc) }));
        }
    }
    for (i, g) in x.installed.iter().enumerate() {
        let art = x.art.get(i).and_then(|a| a.as_ref()).map(art::tile).unwrap_or_else(|| ph(Placeholder::InstalledGames));
        let by = [g.entry.publisher.clone(), store::drive_name(g.medium).to_string()]
            .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        games.push(item(&g.entry.title, by, art, Act::App(AppKind::Installed(i))));
    }
    if x.installed.is_empty() {
        games.push(item("Installed Games",
             if storage.is_some() { "No games installed".into() } else { need_storage.clone() },
             ph(Placeholder::InstalledGames),
             Act::Unavailable(if storage.is_some() { "Download games from the Intella Store".into() } else { need_storage.clone() })));
    }
    games.push(item("PC Library", "Steam, Minecraft and more on this computer".into(), ph(Placeholder::InstalledGames),
                    Act::App(AppKind::PcLibrary)));
    games.extend([
        item("Saved Data",
             if console.bay_b == BayB::Hdd { "HDD module".into() } else { "Internal flash · 16 MB".into() },
             ph(Placeholder::SavedData), Act::Open(PageKind::SavedData)),
    ]);

    let music = vec![
        match audio_cd {
            Some(t) => item("CD Player", format!("Audio CD · {} tracks · {}", t.len(),
                                                 mmss(t.iter().map(|t| t.seconds()).sum())),
                            ph(Placeholder::EmptyCd), Act::App(AppKind::Cd)),
            None => item("CD Player", "No audio CD in Bay A".into(), ph(Placeholder::EmptyCd), un("Insert an audio CD into Bay A")),
        },
        item("Music Library",
             if console.bay_b == BayB::Hdd { "No music copied yet".into() } else { "Requires an HDD module in Bay B".into() },
             ph(Placeholder::MusicLibrary),
             Act::Unavailable("Copy CDs to the hard drive to build a library".into())),
    ];

    let video = vec![
        if dvd {
            item("DVD Player", match bay { BayA::Loaded(Disc::DvdVideo { label }) => label.clone(), _ => String::new() },
                 ph(Placeholder::Display), Act::App(AppKind::Dvd))
        } else {
            item("DVD Player", "No DVD in Bay A".into(), ph(Placeholder::Display), un("Insert a DVD-Video disc into Bay A"))
        },
        item("Video Library",
             if console.bay_b == BayB::Hdd { "No videos copied yet".into() } else { "Requires an HDD module in Bay B".into() },
             ph(Placeholder::Downloads), un("Video copied from the Media/TV module appears here")),
    ];

    let new_fw = console.firmware >= crate::config::Firmware::Horizon2006;
    let store_act = if !online {
        un("No network hardware: fit the Network module in Bay B")
    } else if !new_fw {
        un("The Intella Store needs system software 2.00")
    } else {
        Act::App(AppKind::Store)
    };
    let active: Vec<&Download> = x.downloads.iter().filter(|d| matches!(d.state, DlState::Downloading | DlState::Installing)).collect();
    let dl_sub = match active.as_slice() {
        [] => "No downloads".to_string(),
        [d] => format!("{} · {:.0}%", d.entry.title, d.progress() * 100.0),
        ds => format!("{} downloading", ds.len()),
    };
    let store = vec![
        item("Intella Store",
             if !online { "Requires the Network module or a Tandem Slim".into() }
             else if !new_fw { "Requires system software 2.00".into() }
             else { format!("Connected · {}", console.net_profile.label()) },
             ph(Placeholder::Store), store_act.clone()),
        item("Downloads", dl_sub, ph(Placeholder::Downloads),
             if active.is_empty() { un("Nothing is downloading") } else { store_act }),
        item("Network Status", if online { format!("Connected · {}", console.net_profile.label()) } else { "No network hardware".into() },
             ph(Placeholder::Network { online }),
             Act::Panel(Panel {
                 title: "Network Status".into(),
                 rows: rows(&[
                     ("Hardware", if online { if console.bay_b == BayB::Network { "Network module" } else { "Built-in Ethernet" } } else { "None" }),
                     ("Connection", if online { console.net_profile.label() } else { "None" }),
                 ]),
                 note: if online { None } else { Some("Fit the Network module in Bay B, or use a Tandem Slim.".into()) },
             })),
    ];

    let now = console.now();
    let system = vec![
        item("Profiles",
             profile.map(|p| format!("Signed in as {}", p.name)).unwrap_or_else(|| "Not signed in".into()),
             profile.map(|p| art::avatar(p.avatar, p.colour_rgb())).unwrap_or_else(|| art::avatar(0, [200, 206, 214])),
             Act::Open(PageKind::Profiles)),
        item("System Settings", "Language, screensaver, setup".into(), ph(Placeholder::Settings), Act::Open(PageKind::General)),
        item("Display Settings", console.signal.name().into(), ph(Placeholder::Display), Act::Open(PageKind::Display)),
        item("Sound Settings", format!("Volume {}", console.volume), ph(Placeholder::Sound), Act::Open(PageKind::Sound)),
        item("Date and Time", format!("{}  {}", console.date_string(now), console.time_string(now)), ph(Placeholder::Clock),
             Act::Open(PageKind::DateTime)),
        item("Controller Settings", "Buttons, vibration, LCD".into(), ph(Placeholder::Pad), Act::Open(PageKind::Controller)),
        item("Network Settings", if online { "Connection and store".into() } else { "No network hardware".into() },
             ph(Placeholder::Network { online }), Act::Open(PageKind::Network)),
        item("Hardware", format!("{} · Bay B: {}", console.model.name(), console.bay_b.name()),
             ph(Placeholder::BayB { fitted: console.bay_b != BayB::Empty }), Act::Open(PageKind::Hardware)),
        item("System Information", format!("{} · Firmware {}", console.model.number(), console.firmware.version()),
             ph(Placeholder::SystemInfo), Act::Panel(Panel {
                 title: "System Information".into(),
                 rows: vec![
                     ("Model".into(), format!("Intella {} ({})", console.model.name(), console.model.number())),
                     ("Firmware".into(), console.firmware.version().into()),
                     ("Processor".into(), "Intella C7, 1.0 GHz".into()),
                     ("Graphics".into(), "Intella Lumen, 250 MHz".into()),
                     ("Memory".into(), "64 MB unified DDR".into()),
                     ("Bay A".into(), "6x DVD-ROM".into()),
                     ("Bay B".into(), console.bay_b.name().into()),
                     ("Storage".into(), storage.map(|m| format!("{} GB", m / 1000)).unwrap_or("Internal flash, 16 MB".into())),
                 ],
                 note: None,
             })),
        item("Creator Mode", "Insert a Creator Mode disc".into(), ph(Placeholder::Creator),
             Act::Unavailable("Creator Mode starts from its own disc in Bay A".into())),
    ];
    vec![("System", system), ("Music", music), ("Video", video), ("Games", games), ("Store", store)]
}

impl Home {
    pub fn new(console: &Console, profile: Option<&Profile>, fake_hour: Option<f32>, text: &mut Text) -> Home {
        let bay = BayA::Reading;
        let installed = store::installed(console);
        let installed_art: Vec<Option<Pixmap>> = installed.iter().map(store::art_of).collect();
        let mut cats: Vec<Category> = build(console, profile, &bay, &Extra { installed: &installed, art: &installed_art, downloads: &[] })
            .into_iter()
            .map(|(name, items)| Category {
                name,
                items,
                sel: 0,
                widths: (
                    text.measure(Weight::SemiBold, name, FOCUS_LABEL),
                    text.measure(Weight::Regular, name, REST_LABEL),
                ),
                x: 0.0,
                f: 0.0,
            })
            .collect();
        let cat = cats.iter().position(|c| c.name == "Games").unwrap_or(0);
        let tint = cats[cat].items[0].art.tint.unwrap_or([0; 3]).map(|v| v as f32);
        let tint_amount = if cats[cat].items[0].art.tint.is_some() { 1.0 } else { 0.0 };
        let mut home = Home {
            cats: Vec::new(),
            cat,
            cat_vis: 1.0,
            time: 0.0,
            fade_in: 0.0,
            tint,
            tint_amount,
            panel: None,
            toast: None,
            fake_hour,
            pages: Pages::default(),
            avatar: profile.map(|p| art::avatar(p.avatar, p.colour_rgb())),
            page_vis: 0.0,
            bay,
            source: None,
            cd: None,
            app: None,
            installed,
            installed_art,
            downloads: Vec::new(),
        };
        // Start with everything at its resting place (no animation on entry).
        for c in &mut cats {
            for (i, (y, f)) in Self::item_targets(c).into_iter().enumerate() {
                c.items[i].y = y;
                c.items[i].f = f;
            }
        }
        for (i, (x, f)) in Self::label_targets(&cats, cat).into_iter().enumerate() {
            cats[i].x = x;
            cats[i].f = f;
        }
        home.cats = cats;
        home
    }

    /// Rebuild items after settings or the profile changed, keeping the
    /// selection and animation state.
    pub fn refresh(&mut self, console: &Console, profile: Option<&Profile>) {
        self.avatar = profile.map(|p| art::avatar(p.avatar, p.colour_rgb()));
        self.installed = store::installed(console);
        self.installed_art = self.installed.iter().map(store::art_of).collect();
        self.refresh_items(console, profile);
    }

    /// Rebuild the items only (cheap: no disk access).
    fn refresh_items(&mut self, console: &Console, profile: Option<&Profile>) {
        let x = Extra { installed: &self.installed, art: &self.installed_art, downloads: &self.downloads };
        for (c, (_, items)) in self.cats.iter_mut().zip(build(console, profile, &self.bay, &x)) {
            let old = std::mem::replace(&mut c.items, items);
            for (n, o) in c.items.iter_mut().zip(old) {
                n.y = o.y;
                n.f = o.f;
            }
            c.sel = c.sel.min(c.items.len() - 1);
        }
    }

    /// Bay A changed: load or drop the disc's player and update the menu.
    pub fn set_bay(&mut self, bay: BayA, source: Option<Source>, audio: &Audio, console: &Console, profile: Option<&Profile>) {
        let same_disc = self.bay == bay && self.source == source;
        // A running game keeps running: it sees the change itself.
        let in_game = matches!(self.app, Some(App::Game(_)));
        if !same_disc && in_game {
            self.cd = None;
        }
        if !same_disc && !in_game {
            self.cd = match (&bay, &source) {
                (BayA::Loaded(Disc::Audio { tracks }), Some(src)) => {
                    let mut p = CdPlayer::new(src.clone(), tracks.clone(), audio);
                    if console.has_network() {
                        p.look_up_online();
                    }
                    Some(p)
                }
                _ => None,
            };
            let keep = matches!((&self.app, &bay), (Some(App::Dvd(_)), BayA::Loaded(Disc::DvdVideo { .. }))) && self.source == source;
            if !keep {
                self.app = None;
            }
        }
        self.bay = bay;
        self.source = source;
        self.refresh(console, profile);
    }

    /// A line for the CD Player item while it plays in the background.
    fn now_playing(&self) -> Option<String> {
        let cd = self.cd.as_ref()?;
        let (t, secs) = cd.position()?;
        let state = if cd.paused() { "Paused" } else { "Playing" };
        let name = cd.title(t).map(|s| crate::cdscreen::fit(&s, 22)).unwrap_or_else(|| format!("Track {}", cd.tracks.get(t).map(|t| t.number).unwrap_or(1)));
        Some(format!("{state} · {name} · {}", mmss(secs)))
    }

    pub fn text_entry(&self) -> bool {
        self.pages.text_entry()
    }

    /// True when only the main menu is showing (no page, panel or dialog).
    pub fn at_top(&self) -> bool {
        !self.pages.is_open() && self.panel.is_none()
    }

    /// Target (top, focus) for each item in a category.
    fn item_targets(c: &Category) -> Vec<(f32, f32)> {
        let n = c.items.len();
        let mut out = vec![(0.0, 0.0); n];
        let mut y = SEL_TOP;
        for (i, it) in c.items.iter().enumerate().skip(c.sel) {
            let f = if i == c.sel { 1.0 } else { 0.0 };
            out[i] = (y, f);
            let h = if f > 0.0 { it.art.shape.focused().1 } else { it.art.shape.resting().1 };
            y += h + 12.0;
        }
        let mut bottom = ABOVE_BOTTOM;
        for i in (0..c.sel).rev() {
            let h = c.items[i].art.shape.resting().1;
            out[i] = (bottom - h, 0.0);
            bottom -= h + 10.0;
        }
        out
    }

    /// Target (x, focus) for each category label.
    fn label_targets(cats: &[Category], focus: usize) -> Vec<(f32, f32)> {
        let mut out = vec![(0.0, 0.0); cats.len()];
        out[focus] = (LEFT, 1.0);
        let mut x = LEFT + cats[focus].widths.0 + LABEL_GAP;
        for (i, c) in cats.iter().enumerate().skip(focus + 1) {
            out[i] = (x, 0.0);
            x += c.widths.1 + LABEL_GAP;
        }
        let mut x = LEFT - LABEL_GAP;
        for i in (0..focus).rev() {
            x -= cats[i].widths.1;
            out[i] = (x, 0.0);
            x -= LABEL_GAP;
        }
        out
    }

    pub fn update(&mut self, dt: f32, actions: &[Action], ctx: &mut Ctx) {
        let audio = ctx.audio;
        self.time += dt;
        if let Some(cd) = &mut self.cd {
            cd.tick();
        }
        if let Some((_, t)) = &mut self.toast {
            *t -= dt;
            if *t <= 0.0 {
                self.toast = None;
            }
        }
        // Downloads pause while a game runs: the console has one CPU.
        if !self.in_game() && !self.downloads.is_empty() {
            let before: Vec<DlState> = self.downloads.iter().map(|d| d.state.clone()).collect();
            for d in &mut self.downloads {
                d.tick(dt);
            }
            let mut changed = false;
            for (d, b) in self.downloads.iter().zip(before) {
                if d.state != b {
                    match &d.state {
                        DlState::Done => {
                            self.toast = Some((format!("{} is installed", d.entry.title), 2.6));
                            audio.note(SCALE[5], 0.16, Tone::Pluck);
                            audio.note_after(SCALE[7], 0.2, Tone::Pluck, 0.08);
                            changed = true;
                        }
                        DlState::Failed(e) => self.toast = Some((format!("{}: {}", d.entry.title, e), 2.6)),
                        _ => {}
                    }
                }
            }
            if changed {
                self.refresh(ctx.console, ctx.profile.as_ref());
            } else if (self.time * 4.0).floor() != ((self.time - dt) * 4.0).floor() {
                self.refresh_items(ctx.console, ctx.profile.as_ref());
            }
        }
        match &mut self.app {
            Some(App::Cd(screen)) => {
                if let Some(cd) = &mut self.cd {
                    screen.tick(dt, cd);
                    for &a in actions {
                        screen.handle(a, cd, audio);
                    }
                }
                if screen.closed || self.cd.is_none() {
                    self.app = None;
                }
                return;
            }
            Some(App::Game(screen)) => {
                screen.sync_bay(&self.bay, self.source.as_ref());
                screen.tick(dt, ctx.pad, audio);
                screen.handle_error_input(actions.contains(&Action::Back));
                if screen.closed {
                    screen.stop(audio);
                    self.app = None;
                    // a CD put in during the game: the CD Player picks it up
                    if let (BayA::Loaded(Disc::Audio { tracks }), Some(src)) = (&self.bay, &self.source) {
                        if self.cd.is_none() {
                            self.cd = Some(CdPlayer::new(src.clone(), tracks.clone(), audio));
                        }
                    }
                }
                return;
            }
            Some(App::Dvd(screen)) => {
                screen.tick(dt);
                for &a in actions {
                    screen.handle(a, audio);
                }
                if screen.closed {
                    self.app = None;
                }
                return;
            }
            Some(App::Pc(screen)) => {
                screen.tick(dt);
                for &a in actions {
                    screen.handle(a, audio);
                }
                if let Some(p) = screen.phase_changed.take() {
                    if p != crate::pcscreen::Phase::Off {
                        // the console goes quiet: the CD stops, the game has the speakers
                        if let Some(cd) = &mut self.cd {
                            cd.stop();
                        }
                    }
                    ctx.effects.push(crate::pages::Effect::PcPhase(p));
                }
                if screen.closed {
                    self.app = None;
                }
                return;
            }
            Some(App::Store(screen)) => {
                screen.tick(dt);
                for &a in actions {
                    screen.handle(a, ctx.console, &self.installed, &mut self.downloads, audio);
                }
                let (closed, changed) = (screen.closed, screen.changed);
                screen.changed = false;
                if closed {
                    self.app = None;
                }
                if changed {
                    self.refresh(ctx.console, ctx.profile.as_ref());
                }
                return;
            }
            None => {}
        }
        self.pages.tick(dt);
        let target = if self.pages.is_open() { 1.0 } else { 0.0 };
        self.page_vis += (target - self.page_vis) * (1.0 - (-dt * 12.0).exp());
        self.fade_in = (self.fade_in + dt / 0.9).min(1.0);
        if let Some((_, a)) = &mut self.panel {
            *a = (*a + dt / 0.18).min(1.0);
        }

        for &a in actions {
            if self.pages.is_open() {
                self.pages.handle(a, ctx);
                continue;
            }
            let a = match a {
                Action::Click(x, y) => match self.hit(x as f32, y as f32) {
                    Some(a) => a,
                    None => continue,
                },
                a => a,
            };
            if self.panel.is_some() {
                if matches!(a, Action::Back | Action::Confirm) {
                    self.panel = None;
                    audio.note(SCALE[5], 0.16, Tone::Pluck);
                    audio.note_after(SCALE[3], 0.14, Tone::Pluck, 0.07);
                }
                continue;
            }
            let cat = &mut self.cats[self.cat];
            match a {
                Action::Left | Action::Right => {
                    let next = if a == Action::Left { self.cat.checked_sub(1) } else { Some(self.cat + 1) };
                    match next.filter(|&n| n < self.cats.len()) {
                        Some(n) => {
                            self.cat = n;
                            self.cat_vis = 0.0;
                            audio.note(SCALE[n + 2], 0.2, Tone::Pluck);
                        }
                        None => audio.note(SCALE[0] / 2.0, 0.25, Tone::Thud),
                    }
                }
                Action::Up | Action::Down => {
                    let next = if a == Action::Up { cat.sel.checked_sub(1) } else { Some(cat.sel + 1) };
                    match next.filter(|&n| n < cat.items.len()) {
                        Some(n) => {
                            cat.sel = n;
                            audio.note(SCALE[5 + n % 5], 0.1, Tone::Tick);
                        }
                        None => audio.note(SCALE[0] / 2.0, 0.2, Tone::Thud),
                    }
                }
                Action::Confirm => match &cat.items[cat.sel].act {
                    Act::App(kind) => {
                        let kind = *kind;
                        audio.note(SCALE[3], 0.16, Tone::Pluck);
                        audio.note_after(SCALE[5], 0.16, Tone::Pluck, 0.06);
                        match kind {
                            AppKind::Cd => {
                                if let Some(cd) = &mut self.cd {
                                    if cd.position().is_none() {
                                        cd.play(0);
                                    }
                                    self.app = Some(App::Cd(CdScreen::new(cd)));
                                }
                            }
                            AppKind::Game => {
                                if let Some(cd) = &mut self.cd {
                                    cd.stop();
                                }
                                if let (Some(src), BayA::Loaded(Disc::Game { manifest, .. })) = (&self.source, &self.bay) {
                                    let g = crate::gamescreen::GameScreen::new(src, manifest, ctx.console, ctx.profile.as_ref(), Medium::Disc);
                                    self.app = Some(App::Game(Box::new(g)));
                                }
                            }
                            AppKind::Dvd => {
                                // A playing CD stops: there's one drive.
                                if let Some(cd) = &mut self.cd {
                                    cd.stop();
                                }
                                if let (Some(src), BayA::Loaded(Disc::DvdVideo { label })) = (&self.source, &self.bay) {
                                    self.app = Some(App::Dvd(Box::new(DvdScreen::new(src, label, audio))));
                                }
                            }
                            AppKind::InstallDisc => {
                                if let (Some(src), BayA::Loaded(Disc::Game { manifest: m, .. }), Some(medium)) =
                                    (&self.source, &self.bay, store::drive(ctx.console))
                                {
                                    let entry = store::Entry {
                                        id: m.id.clone(),
                                        title: m.title.clone(),
                                        publisher: m.publisher.clone(),
                                        year: m.year as u32,
                                        version: m.version.clone(),
                                        genre: m.genre.clone(),
                                        blurb: m.blurb.clone(),
                                        flag: m.flag.clone(),
                                        ..Default::default()
                                    };
                                    self.downloads.retain(|d| d.entry.id != entry.id);
                                    self.downloads.push(Download::from_disc(src, entry, medium));
                                    self.refresh_items(ctx.console, ctx.profile.as_ref());
                                }
                            }
                            AppKind::Store => {
                                self.app = Some(App::Store(Box::new(StoreScreen::new(ctx.console))));
                            }
                            AppKind::PcLibrary => {
                                self.app = Some(App::Pc(Box::new(crate::pcscreen::PcScreen::new())));
                            }
                            AppKind::Installed(i) => {
                                if let Some(g) = self.installed.get(i) {
                                    // the CD keeps the drive; an installed game doesn't need it, but
                                    // the console has one audio path
                                    if let Some(cd) = &mut self.cd {
                                        cd.stop();
                                    }
                                    let src = Source::Folder(g.dir.clone());
                                    let text = std::fs::read_to_string(g.dir.join("TANDEM.TOML")).unwrap_or_default();
                                    let mut m: crate::drive::GameManifest = toml::from_str(&text).unwrap_or_default();
                                    if m.title.is_empty() {
                                        m.title = g.entry.title.clone();
                                    }
                                    if m.id.is_empty() {
                                        m.id = g.entry.id.clone();
                                    }
                                    let gs = crate::gamescreen::GameScreen::new(&src, &m, ctx.console, ctx.profile.as_ref(), g.medium);
                                    self.app = Some(App::Game(Box::new(gs)));
                                }
                            }
                        }
                    }
                    Act::Open(kind) => {
                        let kind = kind.clone();
                        audio.note(SCALE[3], 0.16, Tone::Pluck);
                        audio.note_after(SCALE[5], 0.16, Tone::Pluck, 0.06);
                        self.pages.open(kind, ctx);
                    }
                    Act::Panel(p) => {
                        self.panel = Some((p.clone(), 0.0));
                        audio.note(SCALE[3], 0.16, Tone::Pluck);
                        audio.note_after(SCALE[5], 0.16, Tone::Pluck, 0.06);
                    }
                    Act::Shelf => {
                        audio.note(SCALE[3], 0.16, Tone::Pluck);
                        ctx.effects.push(crate::pages::Effect::OpenShelf);
                    }
                    Act::Unavailable(reason) => {
                        self.toast = Some((reason.clone(), 2.6));
                        audio.note(SCALE[0] / 2.0, 0.3, Tone::Thud);
                    }
                },
                _ => {}
            }
        }

        // Animate towards the targets.
        let k = 1.0 - (-dt * 13.0).exp();
        self.cat_vis = (self.cat_vis + dt / 0.25).min(1.0);
        for (i, (x, f)) in Self::label_targets(&self.cats, self.cat).into_iter().enumerate() {
            let c = &mut self.cats[i];
            c.x = lerp(c.x, x, k);
            c.f = lerp(c.f, f, k);
        }
        for c in &mut self.cats {
            for (i, (y, f)) in Self::item_targets(c).into_iter().enumerate() {
                c.items[i].y = lerp(c.items[i].y, y, k);
                c.items[i].f = lerp(c.items[i].f, f, k);
            }
        }
        let c = &self.cats[self.cat];
        let kt = 1.0 - (-dt * 4.0).exp();
        let target = c.items[c.sel].art.tint;
        self.tint_amount = lerp(self.tint_amount, if target.is_some() { 1.0 } else { 0.0 }, kt);
        if let Some(target) = target {
            for j in 0..3 {
                self.tint[j] = lerp(self.tint[j], target[j] as f32, kt);
            }
        }
    }

    fn tile_size(it: &Item) -> (f32, f32) {
        let (fw, fh) = it.art.shape.focused();
        let (rw, rh) = it.art.shape.resting();
        (lerp(rw, fw, it.f), lerp(rh, fh, it.f))
    }

    /// Turn a click into the action it means: pick a category or item, or
    /// open the one already selected. Any click closes an open panel.
    fn hit(&mut self, x: f32, y: f32) -> Option<Action> {
        if self.panel.is_some() {
            return Some(Action::Back);
        }
        if (BAR_Y - 30.0..BAR_Y + 10.0).contains(&y) {
            let i = self.cats.iter().position(|c| {
                let w = lerp(c.widths.1, c.widths.0, c.f);
                x >= c.x - 8.0 && x <= c.x + w + 8.0
            })?;
            return match i.cmp(&self.cat) {
                std::cmp::Ordering::Less => {
                    self.cat = i + 1;
                    Some(Action::Left)
                }
                std::cmp::Ordering::Greater => {
                    self.cat = i - 1;
                    Some(Action::Right)
                }
                std::cmp::Ordering::Equal => None,
            };
        }
        if x < LEFT - 8.0 {
            return None;
        }
        let c = &mut self.cats[self.cat];
        let i = (0..c.items.len()).find(|&i| {
            let (_, h) = Self::tile_size(&c.items[i]);
            y >= c.items[i].y && y <= c.items[i].y + h
        })?;
        if i == c.sel {
            Some(Action::Confirm)
        } else if i < c.sel {
            c.sel = i + 1;
            Some(Action::Up)
        } else {
            c.sel = i - 1;
            Some(Action::Down)
        }
    }

    fn hour(&self, console: &Console) -> f32 {
        self.fake_hour.unwrap_or_else(|| {
            let now = console.now();
            now.hour() as f32 + now.minute() as f32 / 60.0
        })
    }

    /// The controller LCD's picture while a game drives it.
    pub fn lcd(&self) -> Option<Vec<u8>> {
        match &self.app {
            Some(App::Game(g)) => g.lcd(),
            _ => None,
        }
    }

    pub fn in_game(&self) -> bool {
        match &self.app {
            Some(App::Game(_)) => true,
            Some(App::Pc(pc)) => pc.playing(),
            _ => false,
        }
    }

    pub fn quit_game(&mut self, audio: &Audio) {
        if let Some(App::Pc(pc)) = &mut self.app {
            pc.stop_game();
            return;
        }
        if let Some(App::Game(g)) = &mut self.app {
            g.stop(audio);
            self.app = None;
        }
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text, console: &Console, profile: Option<&Profile>) {
        if let Some(App::Game(screen)) = &self.app {
            screen.draw(pix, text);
            return;
        }
        if let Some(App::Dvd(screen)) = &self.app {
            screen.draw(pix, text);
            return;
        }
        let tint = self.tint.map(|v| v.round() as u8);
        background(pix, self.hour(console), self.time, Some((tint, self.tint_amount)));
        if let Some(App::Pc(screen)) = &self.app {
            screen.draw(pix, text);
            if !screen.playing() {
                self.draw_status(pix, text, console, profile);
            }
            return;
        }
        if let Some(App::Store(screen)) = &self.app {
            screen.draw(pix, text, console, &self.installed, &self.downloads);
            self.draw_status(pix, text, console, profile);
            if let Some((msg, t)) = &self.toast {
                let a = (t / 0.3).min(1.0) * ((2.6 - t) / 0.15).min(1.0);
                let w = text.measure(Weight::Regular, msg, 13.0) + 36.0;
                fill_rounded(pix, (W as f32 - w) / 2.0, 392.0, w, 32.0, 16.0, Rgba(10, 12, 20, 200).alpha(a));
                text.draw(pix, Weight::Regular, msg, 13.0, W as f32 / 2.0, 413.0, Rgba::WHITE.alpha(a), Align::Center);
            }
            return;
        }
        if let (Some(App::Cd(screen)), Some(cd)) = (&self.app, &self.cd) {
            screen.draw(pix, text, cd);
            self.draw_status(pix, text, console, profile);
            return;
        }
        let menu = 1.0 - self.page_vis;
        if menu > 0.02 {
            self.draw_bar(pix, text, menu);
            self.draw_items(pix, text, menu);
            hints(pix, text, &[("I", "Select"), ("II", "Back")], menu);
        }
        self.draw_status(pix, text, console, profile);
        if self.page_vis > 0.02 {
            self.pages.draw(pix, text);
        }
        if let Some((p, a)) = &self.panel {
            draw_panel(pix, text, p, *a);
        }
        if let Some((msg, t)) = &self.toast {
            let a = (t / 0.3).min(1.0) * ((2.6 - t) / 0.15).min(1.0);
            let w = text.measure(Weight::Regular, msg, 13.0) + 36.0;
            fill_rounded(pix, (W as f32 - w) / 2.0, 392.0, w, 32.0, 16.0, Rgba(10, 12, 20, 200).alpha(a));
            text.draw(pix, Weight::Regular, msg, 13.0, W as f32 / 2.0, 413.0, Rgba::WHITE.alpha(a), Align::Center);
        }
        if self.fade_in < 1.0 {
            darken(pix, self.fade_in * self.fade_in * (3.0 - 2.0 * self.fade_in));
        }
    }

    fn draw_bar(&self, pix: &mut Pixmap, text: &mut Text, alpha: f32) {
        for c in &self.cats {
            let size = lerp(REST_LABEL, FOCUS_LABEL, c.f);
            // fade out as a label slides off the left edge
            let edge = ((c.x + lerp(c.widths.1, c.widths.0, c.f) - 34.0) / 60.0).clamp(0.0, 1.0);
            let a = lerp(0.5, 1.0, c.f) * edge * alpha;
            if a <= 0.01 {
                continue;
            }
            let weight = if c.f > 0.5 { Weight::SemiBold } else { Weight::Regular };
            if c.x > W as f32 || c.x + c.widths.0 < 0.0 {
                continue;
            }
            text.draw_shadowed(pix, weight, c.name, size, c.x, BAR_Y, Rgba::WHITE.alpha(a), Align::Left);
        }
    }

    fn draw_items(&self, pix: &mut Pixmap, text: &mut Text, alpha: f32) {
        let c = &self.cats[self.cat];
        let vis = self.cat_vis * self.cat_vis * (3.0 - 2.0 * self.cat_vis) * alpha;
        if vis <= 0.0 {
            return;
        }
        for it in &c.items {
            let (w, h) = Self::tile_size(it);
            let y = it.y;
            if y > H as f32 || y + h < 0.0 {
                continue;
            }
            let above = y + h <= ABOVE_BOTTOM + 1.0;
            let a = vis * lerp(if above { 0.55 } else { 0.75 }, 1.0, it.f);
            art::draw_tile(pix, &it.art, LEFT, y, w, h, a, it.f);
            let tx = LEFT + w + 16.0;
            let mid = y + h * 0.5;
            let size = lerp(14.0, 19.0, it.f);
            let weight = if it.f > 0.5 { Weight::SemiBold } else { Weight::Regular };
            text.draw_shadowed(pix, weight, &it.title, size, tx, mid + lerp(5.0, -3.0, it.f), Rgba::WHITE.alpha(a), Align::Left);
            let live = if it.title == "CD Player" { self.now_playing() } else { None };
            let sub = live.as_deref().unwrap_or(&it.sub);
            if it.f > 0.05 {
                text.draw_shadowed(pix, Weight::Regular, sub, 12.0, tx, mid + 15.0,
                                   Rgba(230, 236, 245, 255).alpha(a * it.f * 0.85), Align::Left);
            }
        }
    }

    fn draw_status(&self, pix: &mut Pixmap, text: &mut Text, console: &Console, profile: Option<&Profile>) {
        let mut now = console.now();
        if let Some(h) = self.fake_hour {
            now = now.with_hour(h as u32).and_then(|t| t.with_minute((h.fract() * 60.0) as u32)).unwrap_or(now);
        }
        let s = format!("{}   {}", console.date_string(now), console.time_string(now));
        let w = text.draw_shadowed(pix, Weight::Regular, &s, 14.0, 604.0, 44.0, Rgba::WHITE.alpha(0.92), Align::Right);
        if let (Some(p), Some(a)) = (profile, &self.avatar) {
            let x = 604.0 - w - 24.0;
            let nw = text.draw_shadowed(pix, Weight::Medium, &p.name, 14.0, x, 44.0, Rgba::WHITE.alpha(0.92), Align::Right);
            art::draw_tile(pix, a, x - nw - 30.0, 25.0, 26.0, 26.0, 1.0, 0.0);
        }
    }
}

/// Button hints in the bottom right: Tandem-style square keycaps.
pub fn hints(pix: &mut Pixmap, text: &mut Text, items: &[(&str, &str)], a: f32) {
    crate::ui::hints_at(pix, text, items, a);
}


pub fn draw_panel(pix: &mut Pixmap, text: &mut Text, p: &Panel, a: f32) {
    let a = a * a * (3.0 - 2.0 * a);
    darken(pix, 1.0 - 0.45 * a);
    let (w, h) = (460.0, 64.0 + p.rows.len() as f32 * 26.0 + if p.note.is_some() { 36.0 } else { 12.0 });
    let (x, y) = ((W as f32 - w) / 2.0, (H as f32 - h) / 2.0 - 10.0 + (1.0 - a) * 12.0);
    fill_rounded(pix, x, y, w, h, 10.0, Rgba(14, 16, 22, 225).alpha(a));
    gfx::line(pix, x + 24.0, y + 46.0, x + w - 24.0, y + 46.0, Rgba(255, 255, 255, 40).alpha(a), 1.0);
    text.draw(pix, Weight::SemiBold, &p.title, 19.0, x + 24.0, y + 32.0, Rgba::WHITE.alpha(a), Align::Left);
    let mut ry = y + 72.0;
    for (k, v) in &p.rows {
        text.draw(pix, Weight::Regular, k, 13.5, x + 24.0, ry, Rgba(200, 206, 216, 255).alpha(a), Align::Left);
        text.draw(pix, Weight::Medium, v, 13.5, x + w - 24.0, ry, Rgba::WHITE.alpha(a), Align::Right);
        ry += 26.0;
    }
    if let Some(n) = &p.note {
        text.draw(pix, Weight::Regular, n, 12.0, x + 24.0, ry + 6.0, Rgba(170, 178, 190, 255).alpha(a), Align::Left);
    }
}

// --------------------------------------------------------------------------
// Background: a gradient that follows the time of day, with a slow light ribbon
// --------------------------------------------------------------------------

/// (hour, top colour, bottom colour)
const SKY: [(f32, [u8; 3], [u8; 3]); 9] = [
    (0.0, [10, 14, 38], [3, 4, 14]),
    (4.5, [16, 20, 54], [6, 7, 22]),
    (6.5, [64, 56, 118], [178, 108, 86]),
    (9.0, [34, 82, 148], [96, 146, 198]),
    (15.0, [30, 78, 142], [104, 150, 196]),
    (17.5, [70, 50, 118], [200, 104, 78]),
    (19.5, [34, 32, 84], [70, 42, 80]),
    (21.5, [16, 18, 52], [6, 7, 22]),
    (24.0, [10, 14, 38], [3, 4, 14]),
];

pub fn sky(hour: f32) -> ([u8; 3], [u8; 3]) {
    let h = hour.rem_euclid(24.0);
    let i = SKY.iter().position(|k| k.0 > h).unwrap_or(SKY.len() - 1).max(1);
    let (h0, t0, b0) = SKY[i - 1];
    let (h1, t1, b1) = SKY[i];
    let f = ((h - h0) / (h1 - h0)).clamp(0.0, 1.0);
    let f = f * f * (3.0 - 2.0 * f);
    let mix = |a: [u8; 3], b: [u8; 3]| {
        [0, 1, 2].map(|j| (a[j] as f32 + (b[j] as f32 - a[j] as f32) * f).round() as u8)
    };
    (mix(t0, t1), mix(b0, b1))
}

pub fn background(pix: &mut Pixmap, hour: f32, t: f32, tint: Option<([u8; 3], f32)>) {
    let (mut top, mut bottom) = sky(hour);
    if let Some((tc, amount)) = tint {
        // Lean the sky towards the focused art's colour.
        for j in 0..3 {
            top[j] = lerp(top[j] as f32, tc[j] as f32, 0.30 * amount).round() as u8;
            bottom[j] = lerp(bottom[j] as f32, tc[j] as f32 * 0.6, 0.22 * amount).round() as u8;
        }
    }
    let c = |v: [u8; 3]| tiny_skia::Color::from_rgba8(v[0], v[1], v[2], 255);
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(0.0, 0.0),
        Point::from_xy(0.0, H as f32),
        vec![GradientStop::new(0.0, c(top)), GradientStop::new(1.0, c(bottom))],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let paint = Paint { shader, ..Default::default() };
        pix.fill_rect(Rect::from_xywh(0.0, 0.0, W as f32, H as f32).unwrap(), &paint, Transform::identity(), None);
    }
    ribbon(pix, t, 318.0, 0.0, 26, 0.055);
    ribbon(pix, t * 0.8, 300.0, 2.1, 14, 0.035);
}

fn ribbon(pix: &mut Pixmap, t: f32, cy: f32, phase: f32, lines: usize, alpha: f32) {
    for i in 0..lines {
        let k = i as f32 - lines as f32 / 2.0;
        let mut pb = PathBuilder::new();
        let mut x = -10.0;
        while x <= W as f32 + 10.0 {
            let base = cy
                + 34.0 * (x * 0.0062 + t * 0.16 + phase).sin()
                + 18.0 * (x * 0.0131 - t * 0.11 + phase * 1.7).sin();
            let spread = 1.5 + 1.3 * (x * 0.009 + t * 0.21 + phase).sin();
            let y = base + k * spread + 6.0 * (x * 0.02 + k * 0.15 + t * 0.3).sin() * (k / lines as f32);
            if x < -9.0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
            x += 8.0;
        }
        if let Some(p) = pb.finish() {
            gfx::stroke_path(pix, &p, Rgba::WHITE.alpha(alpha), 1.0);
        }
    }
}
