//! The console's system shell: boot sequence, first-boot setup, the home
//! screen, the quick menu, notifications, the screensaver and powering off.
//! Plus the host menu, which belongs to the simulator on the PC, not to the
//! console.

use tiny_skia::{Pixmap, PixmapPaint, Transform};

use crate::art;
use crate::audio::{Audio, Sound, Tone, SCALE};
use crate::config::Console;
use crate::drive::{BayA, Disc, Drive};
use crate::gfx::{self, Align, Rgba, Text, Weight, H, W};
use crate::home::Home;
use crate::input::Action;
use crate::pages::{Ctx, Effect};
use crate::profiles::{self, Profile};
use crate::quick::{Quick, QuickEvent};
use crate::shelfview::{ShelfEvent, ShelfView};
use crate::setup::Setup;
use crate::ui::{smooth, Notifications};

/// Boot timeline, matched to branding/boot_chord.wav (chord hits at 0.75 s).
const LOGO_IN: f32 = 0.75;
const LOGO_IN_LEN: f32 = 1.0;
const LOGO_OUT: f32 = 4.7;
const LOGO_OUT_LEN: f32 = 0.6;
const BOOT_END: f32 = 5.45;
const POWER_OFF_LEN: f32 = 1.6;

#[derive(Clone, Copy, PartialEq)]
enum AfterPower {
    Quit,
    Reboot,
}

enum Scene {
    Boot { t: f32, started: bool },
    Setup(Box<Setup>),
    Home(Box<Home>),
    /// The picture collapsing like a CRT switching off.
    PowerOff { t: f32, frame: Option<Pixmap>, then: AfterPower },
}

pub struct Shell {
    pub console: Console,
    pub quit: bool,
    pub toggle_fullscreen: bool,
    /// Ask for the window back (a PC game just closed).
    pub focus_request: bool,
    /// Where a PC game is up to: while it runs, input and sound are its.
    pc: crate::pcscreen::Phase,
    /// Names of connected gamepads (kept up to date by the host).
    pub pads: Vec<String>,
    pub pad: crate::runtime::PadState,
    profile: Option<Profile>,
    audio: Audio,
    text: Text,
    scene: Scene,
    logo: Pixmap,
    chord: Option<Sound>,
    host_menu: Option<usize>,
    fake_hour: Option<f32>,
    notes: Notifications,
    quick: Option<Quick>,
    shelf: Option<ShelfView>,
    idle: f32,
    saver: Option<f32>,
    /// Hardware to switch to at the next power-on.
    pending: Option<Console>,
    time: f32,
    applied_volume: Option<(u8, u8)>,
    drive: Drive,
    /// The drive state the home screen last saw.
    bay_seen: u64,
    last_bay: BayA,
}

const HOST_ITEMS: [&str; 4] = ["Resume", "Toggle fullscreen", "Insert / remove Intella Key", "Quit simulator"];

impl Shell {
    pub fn new(console: Console, audio: Audio, fake_hour: Option<f32>, drive: Drive) -> Shell {
        let svg = include_bytes!("../../branding/boot_screen.svg");
        let mut logo = Pixmap::new(W, H).expect("pixmap");
        if let Ok(tree) = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()) {
            resvg::render(&tree, Transform::identity(), &mut logo.as_mut());
        }
        let chord = Sound::from_wav(include_bytes!("../../branding/boot_chord.wav"));
        Shell {
            console,
            quit: false,
            toggle_fullscreen: false,
            focus_request: false,
            pc: crate::pcscreen::Phase::Off,
            pads: Vec::new(),
            pad: Default::default(),
            profile: None,
            audio,
            text: Text::new(),
            scene: Scene::Boot { t: 0.0, started: false },
            logo,
            chord,
            host_menu: None,
            fake_hour,
            notes: Notifications::default(),
            quick: None,
            shelf: None,
            idle: 0.0,
            saver: None,
            pending: None,
            time: 0.0,
            applied_volume: None,
            drive,
            bay_seen: 0,
            last_bay: BayA::NoDrive,
        }
    }

    /// What the console's window should be to gamescope (see host.rs).
    pub fn host_role(&self) -> crate::host::Role {
        use crate::host::Role;
        match self.pc {
            crate::pcscreen::Phase::Running if self.quick.is_some() || self.shelf.is_some() => Role::Menu,
            crate::pcscreen::Phase::Running => Role::Hidden,
            _ => Role::Screen,
        }
    }

    /// True while the on-screen keyboard wants typed text.
    /// The controller LCD's picture, if a game is drawing to it.
    pub fn lcd(&self) -> Option<Vec<u8>> {
        match &self.scene {
            Scene::Home(h) => h.lcd(),
            _ => None,
        }
    }

    pub fn text_entry(&self) -> bool {
        let typing = match &self.scene {
            Scene::Setup(s) => s.text_entry(),
            Scene::Home(h) => h.text_entry(),
            _ => false,
        };
        typing && self.host_menu.is_none()
    }

    fn hour(&self) -> f32 {
        use chrono::Timelike;
        self.fake_hour.unwrap_or_else(|| {
            let n = self.console.now();
            n.hour() as f32 + n.minute() as f32 / 60.0
        })
    }

    fn sign_in(&mut self, p: Profile) {
        self.console.last_profile = Some(p.id.clone());
        self.console.save();
        self.notes.push(&format!("Signed in as {}", p.name), Some(art::avatar(p.avatar, p.colour_rgb())), &self.audio);
        self.profile = Some(p);
        if let Scene::Home(h) = &mut self.scene {
            h.refresh(&self.console, self.profile.as_ref());
        }
    }

    /// After the boot logo: setup on first boot, else sign in and go home.
    fn after_boot(&mut self) {
        if !self.console.first_boot_done {
            self.scene = Scene::Setup(Box::new(Setup::new(&self.console, true, false)));
            return;
        }
        let list = Profile::list();
        if list.is_empty() {
            self.scene = Scene::Setup(Box::new(Setup::new(&self.console, true, true)));
            return;
        }
        let p = self
            .console
            .last_profile
            .as_ref()
            .and_then(|id| list.iter().find(|p| &p.id == id))
            .unwrap_or(&list[0])
            .clone();
        self.go_home();
        self.sign_in(p);
        if self.console.bay_b != crate::config::BayB::Empty {
            let msg = format!("Bay B: {}", self.console.bay_b.name());
            self.notes.push(&msg, Some(art::placeholder(art::Placeholder::BayB { fitted: true })), &self.audio);
        }
        if profiles::intella_key().is_some() {
            self.notes.push("Intella Key detected", Some(art::placeholder(art::Placeholder::SavedData)), &self.audio);
        }
    }

    /// Tell the home screen about Bay A changes, with a notification.
    fn poll_drive(&mut self) {
        let Scene::Home(home) = &mut self.scene else { return };
        let (gen, bay, src) = self.drive.state();
        if gen == self.bay_seen {
            return;
        }
        self.bay_seen = gen;
        let msg = match &bay {
            BayA::Loaded(Disc::Audio { tracks }) => Some(format!("Audio CD · {} tracks", tracks.len())),
            BayA::Loaded(Disc::Game { manifest, .. }) => Some(format!("Game disc: {}", manifest.title)),
            BayA::Loaded(Disc::DvdVideo { label }) => Some(format!("DVD Video: {label}")),
            BayA::Loaded(Disc::Data { label }) => Some(format!("Disc: {label}")),
            BayA::Empty | BayA::TrayOpen if matches!(self.last_bay, BayA::Loaded(_)) => Some("Bay A is empty".into()),
            BayA::NoAccess(_) => Some("Can't read the disc drive".into()),
            _ => None,
        };
        let icon = match &bay {
            BayA::Loaded(Disc::Audio { .. }) => art::Placeholder::EmptyCd,
            BayA::Loaded(_) => art::Placeholder::DataDisc,
            _ => art::Placeholder::NoDisc,
        };
        home.set_bay(bay.clone(), src, &self.audio, &self.console, self.profile.as_ref());
        self.last_bay = bay;
        if let Some(m) = msg {
            self.notes.push(&m, Some(art::placeholder(icon)), &self.audio);
        }
    }

    fn go_home(&mut self) {
        self.bay_seen = 0;
        self.scene = Scene::Home(Box::new(Home::new(&self.console, self.profile.as_ref(), self.fake_hour, &mut self.text)));
        self.audio.note(SCALE[5], 0.06, Tone::Tick);
    }

    fn power_off(&mut self, then: AfterPower) {
        self.quick = None;
        self.saver = None;
        // A descending fall, then the tube's low thump.
        for (i, n) in [9usize, 7, 5, 2].iter().enumerate() {
            self.audio.note_after(SCALE[*n], 0.12, Tone::Pluck, i as f32 * 0.07);
        }
        self.audio.note_after(SCALE[0] / 2.0, 0.3, Tone::Thud, 0.3);
        self.scene = Scene::PowerOff { t: 0.0, frame: None, then };
    }

    fn host_update(&mut self, actions: &[Action]) -> Vec<Action> {
        let mut console_actions = Vec::new();
        for &a in actions {
            if a == Action::HostMenu {
                self.host_menu = if self.host_menu.is_some() { None } else { Some(0) };
                continue;
            }
            let a = match (a, self.host_menu) {
                // Clicking a host menu row selects and confirms it.
                (Action::Click(_, y), Some(_)) => {
                    let row = ((y as f32 - 24.0 - 54.0 + 17.0) / 26.0).floor();
                    if row >= 0.0 && (row as usize) < HOST_ITEMS.len() {
                        self.host_menu = Some(row as usize);
                        Action::Confirm
                    } else {
                        Action::Back
                    }
                }
                _ => a,
            };
            match &mut self.host_menu {
                Some(sel) => match a {
                    Action::Up => *sel = sel.saturating_sub(1),
                    Action::Down => *sel = (*sel + 1).min(HOST_ITEMS.len() - 1),
                    Action::Back => self.host_menu = None,
                    Action::Confirm => {
                        match *sel {
                            0 => {}
                            1 => self.toggle_fullscreen = true,
                            2 => {
                                if profiles::intella_key().is_some() {
                                    profiles::set_intella_key(false);
                                    self.notes.push("Intella Key removed", None, &self.audio);
                                } else {
                                    profiles::reinsert_intella_key();
                                    self.notes.push("Intella Key inserted", Some(art::placeholder(art::Placeholder::SavedData)), &self.audio);
                                }
                            }
                            _ => self.quit = true,
                        }
                        self.host_menu = None;
                    }
                    _ => {}
                },
                None => console_actions.push(a),
            }
        }
        console_actions
    }

    pub fn update(&mut self, dt: f32, actions: &[Action]) {
        self.time += dt;
        let actions = self.host_update(actions);
        // A PC game has the controller. Home still calls up the quick menu
        // over it (which then has the controller), and Back gives up waiting
        // for a game that hasn't started.
        use crate::pcscreen::Phase;
        let menu_up = self.quick.is_some() || self.shelf.is_some();
        let actions: Vec<Action> = match self.pc {
            Phase::Off => actions,
            _ if menu_up => actions,
            Phase::Starting => actions.into_iter().filter(|a| matches!(a, Action::Back | Action::Home)).collect(),
            Phase::Running => actions.into_iter().filter(|a| *a == Action::Home).collect(),
        };
        if self.pc != Phase::Off {
            self.idle = 0.0;
        }
        let paused = self.host_menu.is_some();
        if !paused {
            self.notes.tick(dt);
        }
        let quiet = self.pc != crate::pcscreen::Phase::Off && self.quick.is_none() && self.shelf.is_none();
        let volume = if quiet { (0, 0) } else { (self.console.volume, self.console.ui_sounds) };
        if self.applied_volume != Some(volume) {
            self.audio.set_volume(volume.0, volume.1);
            self.applied_volume = Some(volume);
        }

        // Screensaver: any input wakes the screen and is otherwise ignored.
        let mut actions = actions;
        if !actions.is_empty() {
            self.idle = 0.0;
            if self.saver.is_some() {
                self.saver = None;
                actions.clear();
            }
        } else if !paused {
            self.idle += dt;
        }
        if let Some(t) = &mut self.saver {
            *t += dt;
        }
        let saver_min = self.console.screensaver_min as f32;
        if saver_min > 0.0 && self.idle > saver_min * 60.0 && self.saver.is_none() && matches!(&self.scene, Scene::Home(h) if !h.in_game()) {
            self.saver = Some(0.0);
        }

        // The disc shelf sits above everything but the quick menu's exit.
        if let Some(sv) = &mut self.shelf {
            let mut events: Vec<ShelfEvent> = sv.tick(dt).into_iter().collect();
            for &a in &actions {
                events.extend(sv.handle(a, &self.audio));
            }
            actions.clear();
            for e in events {
                if let ShelfEvent::Tray(t) = e {
                    self.drive.set_tray(t);
                }
            }
            if self.shelf.as_ref().is_some_and(|s| s.gone()) {
                self.shelf = None;
            }
        }
        // The quick menu sits above the home screen and setup.
        if let Some(q) = &mut self.quick {
            q.tick(dt);
            let mut event = None;
            for &a in &actions {
                if let Some(e) = q.handle(a, &self.audio, &self.notes.history, &self.drive) {
                    event = Some(e);
                }
            }
            actions.clear();
            if self.quick.as_ref().is_some_and(|q| q.gone()) {
                self.quick = None;
            }
            match event {
                Some(QuickEvent::SignIn(p)) => self.sign_in(p),
                Some(QuickEvent::Screensaver) => {
                    self.quick = None;
                    self.saver = Some(0.0);
                }
                Some(QuickEvent::Restart) => self.power_off(AfterPower::Reboot),
                Some(QuickEvent::PowerOff) => self.power_off(AfterPower::Quit),
                Some(QuickEvent::Shelf) => self.shelf = Some(ShelfView::new(&self.drive)),
                Some(QuickEvent::QuitGame) => {
                    if let Scene::Home(h) = &mut self.scene {
                        h.quit_game(&self.audio);
                    }
                }
                _ => {}
            }
        } else if !paused && actions.contains(&Action::Home) && matches!(self.scene, Scene::Home(_)) {
            if !self.text_entry() {
                let in_game = matches!(&self.scene, Scene::Home(h) if h.in_game());
                self.quick = Some(Quick::new(self.profile.as_ref(), in_game));
                crate::ui::open_sound(&self.audio);
                actions.clear();
            }
        }

        match &mut self.scene {
            Scene::Boot { t, started } => {
                if !*started {
                    *started = true;
                    if let Some(c) = &self.chord {
                        self.audio.play(c, 0.85);
                    }
                }
                // The boot sequence cannot be skipped: input is ignored.
                if !paused {
                    *t += dt;
                }
                if *t >= BOOT_END {
                    self.after_boot();
                }
            }
            Scene::Setup(s) => {
                if !paused {
                    s.update(dt, &actions, &mut self.console, &self.audio);
                }
                if let Some(done) = s.finished.take() {
                    self.go_home();
                    if let Some(p) = done {
                        self.sign_in(p);
                    } else if let Some(p) = self.profile.clone() {
                        if let Scene::Home(h) = &mut self.scene {
                            h.refresh(&self.console, Some(&p));
                        }
                    }
                }
            }
            Scene::Home(_) if !paused => {
                self.poll_drive();
                let Scene::Home(home) = &mut self.scene else { return };
                if self.quick.is_some() || self.shelf.is_some() {
                    return;
                }
                let mut ctx = Ctx {
                    console: &mut self.console,
                    profile: &mut self.profile,
                    audio: &self.audio,
                    pads: &self.pads,
                    pad: self.pad,
                    effects: Vec::new(),
                };
                let actions: Vec<Action> = actions.into_iter().filter(|a| *a != Action::Home).collect();
                home.update(dt, &actions, &mut ctx);
                let effects = std::mem::take(&mut ctx.effects);
                let mut refresh = false;
                for e in effects {
                    match e {
                        Effect::Notify(t, icon) => self.notes.push(&t, icon, &self.audio),
                        Effect::Refresh => refresh = true,
                        Effect::OpenShelf => self.shelf = Some(ShelfView::new(&self.drive)),
                        Effect::PcPhase(p) => {
                            self.pc = p;
                            if p == crate::pcscreen::Phase::Off {
                                self.focus_request = true;
                                self.quick = None;
                                self.shelf = None;
                            }
                        }
                        Effect::SignIn(p) => self.sign_in(p),
                        Effect::RunSetup => {
                            let make = self.profile.is_none();
                            self.scene = Scene::Setup(Box::new(Setup::new(&self.console, make, false)));
                            return;
                        }
                        Effect::PowerCycle(next) => {
                            self.pending = Some(next);
                            self.power_off(AfterPower::Reboot);
                            return;
                        }
                    }
                }
                if refresh {
                    // A deleted profile can't stay signed in.
                    if let Some(p) = &self.profile {
                        if !Profile::list().iter().any(|q| q.id == p.id) {
                            self.profile = None;
                        }
                    }
                    if let Scene::Home(h) = &mut self.scene {
                        h.refresh(&self.console, self.profile.as_ref());
                    }
                }
            }
            Scene::Home(_) => {}
            Scene::PowerOff { t, then, .. } => {
                *t += dt;
                if *t >= POWER_OFF_LEN {
                    match *then {
                        AfterPower::Quit => self.quit = true,
                        AfterPower::Reboot => {
                            if let Some(next) = self.pending.take() {
                                self.console = next;
                                self.console.save();
                            }
                            self.notes = Notifications::default();
                            self.scene = Scene::Boot { t: 0.0, started: false };
                        }
                    }
                }
            }
        }
    }

    pub fn draw(&mut self, pix: &mut Pixmap) {
        // Over a running PC game only the menus are drawn; the rest is
        // transparent and the game shows through (see host.rs).
        if self.pc == crate::pcscreen::Phase::Running {
            pix.fill(tiny_skia::Color::from_rgba8(0, 0, 0, 0));
            if self.quick.is_some() || self.shelf.is_some() {
                pix.fill(tiny_skia::Color::from_rgba8(0, 0, 0, 120));
            }
            self.notes.draw(pix, &mut self.text);
            if let Some(q) = &self.quick {
                q.draw(pix, &mut self.text);
            }
            if let Some(s) = &self.shelf {
                s.draw(pix, &mut self.text);
            }
            return;
        }
        let hour = self.hour();
        match &mut self.scene {
            Scene::Boot { t, .. } => {
                pix.fill(tiny_skia::Color::BLACK);
                let o = smooth((*t - LOGO_IN) / LOGO_IN_LEN) * (1.0 - smooth((*t - LOGO_OUT) / LOGO_OUT_LEN));
                if o > 0.0 {
                    let paint = PixmapPaint { opacity: o, ..Default::default() };
                    pix.draw_pixmap(0, 0, self.logo.as_ref(), &paint, Transform::identity(), None);
                }
            }
            Scene::Setup(s) => s.draw(pix, &mut self.text, hour, self.time),
            Scene::Home(home) => {
                home.draw(pix, &mut self.text, &self.console, self.profile.as_ref());
            }
            Scene::PowerOff { t, frame, .. } => {
                // The framebuffer still holds the last picture: keep it.
                let frame = frame.get_or_insert_with(|| pix.clone());
                draw_power_off(pix, frame, *t);
            }
        }
        if let Some(t) = self.saver {
            draw_screensaver(pix, &mut self.text, &self.console, t, self.time);
        } else {
            if !matches!(self.scene, Scene::PowerOff { .. } | Scene::Boot { .. }) {
                self.notes.draw(pix, &mut self.text);
            }
            if let Some(q) = &self.quick {
                q.draw(pix, &mut self.text);
            }
            if let Some(s) = &self.shelf {
                s.draw(pix, &mut self.text);
            }
        }
        if let Some(sel) = self.host_menu {
            self.draw_host_menu(pix, sel);
        }
    }

    /// Deliberately plain and utilitarian, so it never reads as part of the console.
    fn draw_host_menu(&mut self, pix: &mut Pixmap, sel: usize) {
        gfx::fill_rect(pix, 0.0, 0.0, W as f32, H as f32, Rgba(0, 0, 0, 150));
        let (x, y, w, h) = (24.0, 24.0, 300.0, 64.0 + HOST_ITEMS.len() as f32 * 26.0);
        gfx::fill_rect(pix, x, y, w, h, Rgba(28, 28, 28, 245));
        gfx::fill_rect(pix, x, y, w, 26.0, Rgba(200, 160, 40, 255));
        let t = &mut self.text;
        t.draw(pix, Weight::SemiBold, "HOST  ·  Tandem simulator", 12.0, x + 10.0, y + 17.5, Rgba(20, 20, 20, 255), Align::Left);
        for (i, item) in HOST_ITEMS.iter().enumerate() {
            let iy = y + 54.0 + i as f32 * 26.0;
            if i == sel {
                gfx::fill_rect(pix, x + 6.0, iy - 17.0, w - 12.0, 24.0, Rgba(70, 70, 70, 255));
            }
            t.draw(pix, Weight::Regular, item, 13.0, x + 14.0, iy, Rgba(235, 235, 235, 255), Align::Left);
        }
        t.draw(pix, Weight::Regular, "F10 to close", 11.0, x + 14.0, y + h - 10.0, Rgba(150, 150, 150, 255), Align::Left);
    }
}

/// A CRT switching off: the picture brightens and squashes to a line, the
/// line shrinks to a dot, the dot fades.
fn draw_power_off(pix: &mut Pixmap, frame: &Pixmap, t: f32) {
    pix.fill(tiny_skia::Color::BLACK);
    let (w, h) = (W as f32, H as f32);
    if t < 0.2 {
        let k = smooth(t / 0.2);
        let sy = (1.0 - k).max(0.006);
        let tr = Transform::from_row(1.0, 0.0, 0.0, sy, 0.0, h / 2.0 * (1.0 - sy));
        pix.draw_pixmap(0, 0, frame.as_ref(), &PixmapPaint::default(), tr, None);
        gfx::fill_rect(pix, 0.0, h / 2.0 * (1.0 - sy), w, h * sy, Rgba::WHITE.alpha(k * 0.85));
    } else if t < 0.45 {
        let k = smooth((t - 0.2) / 0.25);
        let lw = w * (1.0 - k).max(0.01);
        gfx::fill_rect(pix, (w - lw) / 2.0, h / 2.0 - 1.5, lw, 3.0, Rgba(235, 240, 255, 255));
    } else if t < 1.1 {
        let k = 1.0 - smooth((t - 0.45) / 0.65);
        if let Some(c) = gfx::circle(w / 2.0, h / 2.0, 2.5 + 2.0 * k) {
            gfx::fill_path(pix, &c, Rgba(235, 240, 255, 255).alpha(k));
        }
    }
}

/// Screensaver: the menu fades almost to black and a small clock drifts
/// slowly so nothing burns into the tube.
fn draw_screensaver(pix: &mut Pixmap, text: &mut Text, console: &Console, t: f32, time: f32) {
    let k = smooth(t / 1.5);
    gfx::darken(pix, 1.0 - 0.9 * k);
    let now = console.now();
    let x = 320.0 + 180.0 * (time * 0.031).sin();
    let y = 240.0 + 150.0 * (time * 0.023 + 1.3).sin();
    text.draw(pix, Weight::Light, &console.time_string(now), 34.0, x, y, Rgba::WHITE.alpha(0.55 * k), Align::Center);
    text.draw(pix, Weight::Regular, &console.date_string(now), 13.0, x, y + 24.0, Rgba::WHITE.alpha(0.4 * k), Align::Center);
}
