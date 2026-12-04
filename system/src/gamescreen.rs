//! A running game: the licence screen while the disc spins up, then the
//! game's own picture, with Creator Mode's performance overlay on top.

use tiny_skia::Pixmap;

use crate::audio::Audio;
use crate::config::{BayB, Console, LcdMode};
use crate::drive::{self, BayA, Disc, GameManifest, Source};
use crate::gfx::{self, fill_rounded, Align, Rgba, Text, Weight};
use crate::profiles::Profile;
use crate::runtime::{conduit, Game, Hw, PadState, State};

pub struct GameScreen {
    pub title: String,
    game: Option<Game>,
    error: Option<String>,
    /// Time on the licence screen.
    intro: f32,
    acc: f32,
    pub closed: bool,
    perf: bool,
    attached: bool,
    pub lcd_mode: LcdMode,
    /// The game's identity, to recognise its disc when it comes back.
    id: String,
    title_key: String,
    /// Bay A as last passed to `sync_bay`.
    bay_seen: Option<(BayA, Option<Source>)>,
    source: Source,
}

impl GameScreen {
    pub fn new(src: &Source, m: &GameManifest, console: &Console, profile: Option<&Profile>, medium: conduit::Medium) -> GameScreen {
        let mut s = GameScreen {
            title: m.title.clone(),
            game: None,
            error: None,
            intro: 0.0,
            acc: 0.0,
            closed: false,
            perf: std::env::var("TANDEM_PERF").is_ok_and(|v| v != "0"),
            attached: false,
            lcd_mode: console.lcd,
            id: m.id.clone(),
            title_key: m.title.clone(),
            bay_seen: None,
            source: src.clone(),
        };
        let entry = if m.entry.is_empty() { "GAME.WASM".to_string() } else { m.entry.clone() };
        let disc = conduit::Disc::open(src);
        let wasm = match disc.find(&entry) {
            Some(_) => drive::read_source_file(src, &entry).or_else(|| {
                // folder discs keep nested paths
                if let Source::Folder(p) = src { std::fs::read(p.join(&entry)).ok() } else { None }
            }),
            None => None,
        };
        let Some(wasm) = wasm else {
            s.error = Some(format!("The disc's program ({}) can't be read.", entry));
            return s;
        };
        let saves = profile.and_then(|p| p.saves_dir()).unwrap_or_else(|| crate::config::data_dir().unwrap_or_default().join("guest-saves"));
        let hw = Hw {
            gpu: crate::runtime::gpu::Gpu::new(),
            chorus: crate::runtime::chorus::Chorus::new(),
            conduit: {
                let mut c = conduit::Conduit::new(disc);
                c.medium = medium;
                c
            },
            pad: PadState::default(),
            frame: 0,
            frame_start: 0,
            used: 0,
            vsync: false,
            log: Vec::new(),
            saves,
            game_id: if m.id.is_empty() { m.title.replace(|c: char| !c.is_ascii_alphanumeric(), "-").to_lowercase() } else { m.id.clone() },
            title: m.title.clone(),
            bay_b: match console.bay_b {
                BayB::Empty | BayB::MediaTv => lumen::bay_b::EMPTY,
                BayB::DvdDrive => lumen::bay_b::DVD,
                BayB::Hdd => lumen::bay_b::HDD,
                BayB::Network => lumen::bay_b::NETWORK,
                BayB::Overdrive => lumen::bay_b::OVERDRIVE,
            },
            unix_time: console.now().timestamp(),
            exit: false,
            ram: (0, 0),
            lcd: vec![0; lumen::lcd::BYTES],
            lcd_next: None,
            lcd_used: false,
            bay: if medium == conduit::Medium::Disc { lumen::bay::GAME } else { lumen::bay::EMPTY },
            bay_changes: 0,
            cd: None,
        };
        match Game::load(&wasm, hw) {
            Ok(g) => s.game = Some(g),
            Err(e) => s.error = Some(e),
        }
        s
    }

    pub fn tick(&mut self, dt: f32, pad: PadState, audio: &Audio) {
        if self.intro < INTRO {
            self.intro += dt;
            return;
        }
        let Some(game) = &mut self.game else { return };
        if !self.attached {
            audio.attach(&game.hw.lock().unwrap().chorus.stream);
            self.attached = true;
        }
        // One console frame per 1/60 s, catching up at most two at once.
        self.acc = (self.acc + dt).min(2.0 / 60.0);
        while self.acc >= 1.0 / 60.0 - 1e-4 {
            self.acc -= 1.0 / 60.0;
            game.frame(pad);
            if !matches!(game.state, State::Running) {
                break;
            }
        }
        match &game.state {
            State::Running => {}
            State::Exited => self.closed = true,
            State::Crashed(e) => {
                let log = game.hw.lock().unwrap().log.iter().rev().take(4).rev().cloned().collect::<Vec<_>>().join("\n");
                eprintln!("game crashed: {e}");
                self.error = Some(if log.is_empty() { first_line(e) } else { format!("{}\n{}", first_line(e), log) });
                audio.detach();
                self.game = None;
            }
        }
    }

    /// Bay A as the home screen sees it, every frame: the game keeps running
    /// whatever goes in or out. Its own disc makes reads work again; an
    /// audio CD becomes the Chorus's CD input.
    pub fn sync_bay(&mut self, bay: &BayA, src: Option<&Source>) {
        if self.bay_seen.as_ref().is_some_and(|(b, s)| b == bay && s.as_ref() == src) {
            return;
        }
        let first = self.bay_seen.is_none();
        self.bay_seen = Some((bay.clone(), src.cloned()));
        let Some(game) = &self.game else { return };
        let mut hw = game.hw.lock().unwrap();
        let ours = |m: &GameManifest| if self.id.is_empty() { m.title == self.title_key } else { m.id == self.id };
        let state = match bay {
            BayA::Empty | BayA::NoDrive | BayA::NoAccess(_) => lumen::bay::EMPTY,
            BayA::TrayOpen => lumen::bay::OPEN,
            BayA::Reading => lumen::bay::READING,
            BayA::Loaded(Disc::Game { manifest, .. }) if ours(manifest) => lumen::bay::GAME,
            BayA::Loaded(Disc::Audio { .. }) => lumen::bay::AUDIO,
            BayA::Loaded(_) => lumen::bay::OTHER,
        };
        // a copy of the disc somewhere else (another image, the drive): read from there
        if state == lumen::bay::GAME {
            if let Some(s) = src {
                if *s != self.source && hw.conduit.medium == conduit::Medium::Disc {
                    hw.conduit.disc = conduit::Disc::open(s);
                    self.source = s.clone();
                }
            }
        }
        hw.conduit.present = state == lumen::bay::GAME;
        hw.cd = match (bay, src) {
            (BayA::Loaded(Disc::Audio { tracks }), Some(s)) => Some(crate::cdaudio::CdPlayer::for_game(s.clone(), tracks.clone())),
            _ => None,
        };
        hw.chorus.cd = hw.cd.as_ref().map(|p| p.stream());
        if hw.bay != state || !first {
            hw.bay_changes += 1;
        }
        hw.bay = state;
    }

    /// Back (II) dismisses the error screen.
    pub fn handle_error_input(&mut self, back: bool) {
        if self.error.is_some() && back {
            self.closed = true;
        }
    }

    pub fn perf(&self) -> Option<crate::runtime::Perf> {
        self.game.as_ref().map(|g| g.perf)
    }

    pub fn has_error(&self) -> bool {
        self.error.is_some()
    }

    pub fn stop(&mut self, audio: &Audio) {
        if self.attached {
            audio.detach();
            self.attached = false;
        }
        self.game = None;
    }

    /// The controller LCD's picture, once the game has drawn to it.
    pub fn lcd(&self) -> Option<Vec<u8>> {
        let hw = self.game.as_ref()?.hw.lock().ok()?;
        hw.lcd_used.then(|| hw.lcd.clone())
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text) {
        pix.fill(tiny_skia::Color::BLACK);
        if self.intro < INTRO && self.error.is_none() {
            // Licence screen.
            let t = self.intro;
            let a = (t / 0.4).min(1.0) * ((INTRO - t) / 0.4).clamp(0.0, 1.0);
            text.draw(pix, Weight::Light, "intella", 30.0, 320.0, 226.0, Rgba::WHITE.alpha(0.9 * a), Align::Center);
            text.draw(pix, Weight::Medium, "TANDEM", 10.0, 320.0, 246.0, Rgba(190, 200, 215, 255).alpha(0.8 * a), Align::Center);
            text.draw(pix, Weight::Regular, "Licensed by Intella for play on the Tandem entertainment system", 10.0, 320.0, 420.0,
                      Rgba::WHITE.alpha(0.45 * a), Align::Center);
            return;
        }
        if let Some(e) = &self.error {
            fill_rounded(pix, 100.0, 170.0, 440.0, 150.0, 10.0, Rgba(20, 24, 34, 240));
            text.draw(pix, Weight::SemiBold, "The game has stopped", 18.0, 124.0, 204.0, Rgba::WHITE, Align::Left);
            for (i, l) in e.lines().take(5).enumerate() {
                let l: String = l.chars().take(70).collect();
                text.draw(pix, Weight::Regular, &l, 11.0, 124.0, 228.0 + i as f32 * 15.0, Rgba::WHITE.alpha(0.7), Align::Left);
            }
            text.draw(pix, Weight::Regular, "II  Return to the home screen", 11.0, 516.0, 306.0, Rgba::WHITE.alpha(0.6), Align::Right);
            return;
        }
        let Some(game) = &self.game else { return };
        {
            let hw = game.hw.lock().unwrap();
            hw.gpu.front_rgba(pix.data_mut());
            if self.lcd_mode == LcdMode::Overlay && hw.lcd_used {
                crate::lcd::draw_overlay(pix, &hw.lcd);
            }
        }
        if self.perf {
            let p = &game.perf;
            fill_rounded(pix, 8.0, 8.0, 178.0, 84.0, 5.0, Rgba(0, 0, 0, 170));
            let bar = |pix: &mut Pixmap, y: f32, v: f32, col: Rgba| {
                gfx::fill_rect(pix, 60.0, y - 7.0, 116.0, 6.0, Rgba(255, 255, 255, 40));
                gfx::fill_rect(pix, 60.0, y - 7.0, 116.0 * v.min(1.0), 6.0, if v > 1.0 { Rgba(255, 90, 80, 255) } else { col });
            };
            let rows = [("CPU", p.cpu, Rgba(90, 232, 214, 255)), ("GPU", p.gpu, Rgba(250, 190, 90, 255)), ("FIFO", p.fifo, Rgba(190, 150, 250, 255))];
            for (i, (l, v, c)) in rows.iter().enumerate() {
                let y = 24.0 + i as f32 * 13.0;
                text.draw(pix, Weight::Medium, l, 9.0, 16.0, y, Rgba::WHITE.alpha(0.8), Align::Left);
                bar(pix, y, *v, *c);
            }
            let info = format!("{} tris  {}k px  {} voices{}", p.triangles, p.pixels / 1000, p.voices, if p.disc { "  DISC" } else { "" });
            text.draw(pix, Weight::Regular, &info, 9.0, 16.0, 66.0, Rgba::WHITE.alpha(0.7), Align::Left);
            let info = format!("RAM {:.1} MB  dropped {}", p.ram as f32 / 1048576.0, p.dropped);
            text.draw(pix, Weight::Regular, &info, 9.0, 16.0, 80.0, Rgba::WHITE.alpha(0.7), Align::Left);
        }
    }
}

const INTRO: f32 = 2.2;

fn first_line(e: &str) -> String {
    e.lines().find(|l| !l.trim().is_empty()).unwrap_or("Unknown error").chars().take(160).collect()
}
