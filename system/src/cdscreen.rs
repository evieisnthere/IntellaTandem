//! The CD player screen, styled after the console's own front panel: a
//! teal VFD readout over the Horizon background, a spinning disc, level
//! meters and the track list.

use tiny_skia::Pixmap;

use crate::audio::Audio;
use crate::cdaudio::{CdPlayer, Repeat};
use crate::gfx::{self, fill_rounded, Align, Rgba, Text, Weight};
use crate::input::Action;
use crate::ui::{self, smooth};
use crate::visualiser::Visualiser;

/// The console's VFD colour.
pub const VFD: Rgba = Rgba(90, 232, 214, 255);

pub struct CdScreen {
    pub sel: usize,
    appear: f32,
    spin: f32,
    pub closed: bool,
    viz: Visualiser,
    /// Full-screen visualiser, and how far it has faded in.
    full: bool,
    full_k: f32,
    /// Seconds without input; the visualiser takes over after a while.
    idle: f32,
    /// The mode name, shown briefly when it changes.
    label: f32,
    cover_gen: u32,
}

/// Idle seconds of playback before the visualiser fills the screen.
const AUTO_VIZ: f32 = 25.0;

/// Shorten to `n` characters with an ellipsis.
pub fn fit(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>().trim_end())
    }
}

pub fn mmss(secs: f32) -> String {
    let s = secs.max(0.0) as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

impl CdScreen {
    pub fn new(player: &CdPlayer) -> CdScreen {
        let sel = player.position().map(|p| p.0).unwrap_or(0);
        CdScreen { sel, appear: 0.0, spin: 0.0, closed: false, viz: Visualiser::new(), full: false, full_k: 0.0, idle: 0.0, label: 0.0, cover_gen: 0 }
    }

    pub fn tick(&mut self, dt: f32, player: &CdPlayer) {
        self.appear = (self.appear + dt / 0.25).min(1.0);
        let playing = player.playing() && !player.paused();
        if playing {
            // 500 rpm or so, slowed for the eye
            self.spin += dt * 4.0;
        }
        if player.cover_gen != self.cover_gen {
            self.cover_gen = player.cover_gen;
            self.viz.art = player.cover.clone();
        }
        let (frames, rate) = player.scope();
        self.viz.update(dt, &frames, rate, playing);
        self.idle += dt;
        if playing && self.idle > AUTO_VIZ && !self.full {
            self.full = true;
            self.label = 2.5;
        }
        self.full_k = (self.full_k + if self.full { dt / 0.6 } else { -dt / 0.3 }).clamp(0.0, 1.0);
        self.label = (self.label - dt).max(0.0);
    }

    pub fn handle(&mut self, a: Action, player: &mut CdPlayer, audio: &Audio) {
        self.idle = 0.0;
        let n = player.tracks.len();
        // III: open the visualiser, then step through its modes
        if a == Action::Alt {
            if self.full {
                self.viz.mode = self.viz.mode.step(1);
            }
            self.full = true;
            self.label = 2.5;
            ui::tick(audio, 2);
            return;
        }
        if self.full {
            match a {
                Action::Back | Action::Click(..) => {
                    self.full = false;
                    ui::tick(audio, 0);
                    return;
                }
                Action::Up | Action::Down => {
                    self.viz.mode = self.viz.mode.step(if a == Action::Down { 1 } else { -1 });
                    self.label = 2.5;
                    ui::tick(audio, 2);
                    return;
                }
                _ => {} // play/pause and skip still work
            }
        }
        let a = match a {
            Action::Click(x, y) => {
                let (x, y) = (x as f32, y as f32);
                if x > 360.0 && y > 150.0 {
                    let i = ((y - 150.0 + 18.0) / 24.0 + self.scroll(n)).floor();
                    if i >= 0.0 && (i as usize) < n {
                        if self.sel == i as usize {
                            Action::Confirm
                        } else {
                            self.sel = i as usize;
                            ui::tick(audio, self.sel);
                            return;
                        }
                    } else {
                        return;
                    }
                } else if y > 400.0 {
                    Action::Start
                } else {
                    return;
                }
            }
            a => a,
        };
        match a {
            Action::Up | Action::Down => {
                let next = if a == Action::Up { self.sel.checked_sub(1) } else { Some(self.sel + 1) };
                match next.filter(|&s| s < n) {
                    Some(s) => {
                        self.sel = s;
                        ui::tick(audio, s);
                    }
                    None => ui::thud(audio),
                }
            }
            Action::Confirm => {
                let current = player.position().map(|p| p.0);
                if current == Some(self.sel) && player.playing() {
                    player.toggle_pause();
                } else {
                    player.play(self.sel);
                }
                ui::tick(audio, 3);
            }
            Action::Left | Action::Right => {
                // previous / next track
                let cur = player.position().map(|p| p.0).unwrap_or(self.sel);
                let pos = player.position().map(|p| p.1).unwrap_or(0.0);
                let target = if a == Action::Right {
                    (cur + 1 < n).then_some(cur + 1)
                } else if pos > 3.0 {
                    Some(cur)
                } else {
                    cur.checked_sub(1)
                };
                match target {
                    Some(t) => {
                        player.play(t);
                        self.sel = t;
                        ui::tick(audio, t);
                    }
                    None => ui::thud(audio),
                }
            }
            Action::Start => {
                let next = match player.repeat {
                    Repeat::Off => Repeat::Disc,
                    Repeat::Disc => Repeat::Track,
                    Repeat::Track => Repeat::Off,
                };
                player.set_repeat(next);
                ui::tick(audio, 1);
            }
            Action::Back => {
                ui::close_sound(audio);
                self.closed = true;
            }
            _ => {}
        }
    }

    fn scroll(&self, n: usize) -> f32 {
        (self.sel as f32 - 5.0).clamp(0.0, (n as f32 - 11.0).max(0.0))
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text, player: &CdPlayer) {
        let a = smooth(self.appear);
        let fk = smooth(self.full_k);
        if fk >= 1.0 {
            self.draw_full(pix, text, player, a);
            return;
        }
        gfx::darken(pix, 1.0 - 0.45 * a);
        let pos = player.position();
        let (track, secs) = pos.unwrap_or((self.sel, 0.0));
        let total: f32 = player.tracks.iter().map(|t| t.seconds()).sum();
        let length = player.tracks.get(track).map(|t| t.seconds()).unwrap_or(0.0);

        let (title, by) = match &player.album {
            Some((album, artist)) => (fit(album, 30), if artist.is_empty() { "Audio CD".to_string() } else { fit(artist, 30) }),
            None => ("CD Player".to_string(), "Audio CD".to_string()),
        };
        text.draw_shadowed(pix, Weight::SemiBold, &title, 24.0, 56.0, 72.0, Rgba::WHITE.alpha(a), Align::Left);
        text.draw_shadowed(pix, Weight::Regular, &format!("{by}  ·  {} tracks  ·  {}", player.tracks.len(), mmss(total)),
                           13.0, 56.0, 94.0, Rgba::WHITE.alpha(0.65 * a), Align::Left);

        // The disc, ringed by the music.
        self.viz.halo(pix, a * (1.0 - fk), 150.0, 228.0, 0.62, self.viz.art.as_ref());
        // VFD readout.
        let (vx, vy) = (56.0, 340.0);
        fill_rounded(pix, vx, vy - 26.0, 260.0, 74.0, 6.0, Rgba(2, 6, 8, 200).alpha(a));
        let status = if !player.playing() {
            "STOP"
        } else if player.paused() {
            "PAUSE"
        } else {
            "PLAY"
        };
        let glow = |pix: &mut Pixmap, text: &mut Text, s: &str, size: f32, x: f32, y: f32, w: Weight, al: Align| {
            text.draw(pix, w, s, size, x, y + 1.0, VFD.alpha(0.25 * a), al);
            text.draw(pix, w, s, size, x, y, VFD.alpha(a), al);
        };
        glow(pix, text, &format!("{:02}", player.tracks.get(track).map(|t| t.number).unwrap_or(1)), 34.0, vx + 16.0, vy + 22.0, Weight::Light, Align::Left);
        glow(pix, text, &mmss(secs), 34.0, vx + 160.0, vy + 22.0, Weight::Light, Align::Right);
        glow(pix, text, status, 10.0, vx + 174.0, vy - 4.0, Weight::Medium, Align::Left);
        let rep = match player.repeat {
            Repeat::Off => "",
            Repeat::Disc => "REPEAT",
            Repeat::Track => "REPEAT 1",
        };
        glow(pix, text, rep, 10.0, vx + 174.0, vy + 10.0, Weight::Medium, Align::Left);
        glow(pix, text, "TRACK", 9.0, vx + 16.0, vy - 6.0, Weight::Medium, Align::Left);
        // level meters
        let lv = player.levels();
        for (i, l) in lv.iter().enumerate() {
            let y = vy + 32.0 + i as f32 * 6.0;
            let segs = ((l.sqrt() * 24.0) as usize).min(24);
            for s in 0..24 {
                let on = s < segs;
                gfx::fill_rect(pix, vx + 16.0 + s as f32 * 9.6, y, 7.0, 3.0,
                               if on { VFD.alpha(a) } else { VFD.alpha(0.12 * a) });
            }
        }
        // progress
        let frac = if length > 0.0 { (secs / length).clamp(0.0, 1.0) } else { 0.0 };
        gfx::fill_rect(pix, vx, vy + 60.0, 260.0, 2.0, Rgba::WHITE.alpha(0.2 * a));
        gfx::fill_rect(pix, vx, vy + 60.0, 260.0 * frac, 2.0, Rgba::WHITE.alpha(0.9 * a));
        text.draw(pix, Weight::Regular, &mmss(length), 11.0, vx + 260.0, vy + 76.0, Rgba::WHITE.alpha(0.6 * a), Align::Right);

        if let Some(e) = player.error() {
            text.draw_shadowed(pix, Weight::Regular, &e, 12.0, 56.0, 126.0, Rgba(255, 190, 120, 255).alpha(a), Align::Left);
        }

        // Track list.
        let n = player.tracks.len();
        let scroll = self.scroll(n);
        let lx = 380.0;
        for (i, t) in player.tracks.iter().enumerate() {
            let y = 150.0 + (i as f32 - scroll) * 24.0;
            if !(130.0..=410.0).contains(&y) {
                continue;
            }
            let f = i == self.sel;
            if f {
                ui::band(pix, lx - 14.0, y - 17.0, 240.0, 24.0, a);
            }
            let playing = pos.map(|p| p.0) == Some(i) && player.playing();
            if playing {
                let mut pb = tiny_skia::PathBuilder::new();
                pb.move_to(lx - 6.0, y - 10.0);
                pb.line_to(lx + 1.0, y - 5.5);
                pb.line_to(lx - 6.0, y - 1.0);
                pb.close();
                if let Some(p) = pb.finish() {
                    gfx::fill_path(pix, &p, VFD.alpha(a));
                }
            }
            let al = if f { 1.0 } else { 0.7 };
            let w = if f { Weight::SemiBold } else { Weight::Regular };
            text.draw_shadowed(pix, w, &format!("{:02}", t.number), 14.0, lx + 10.0, y, Rgba::WHITE.alpha(al * a * 0.7), Align::Left);
            let name = player.title(i).filter(|s| !s.is_empty()).map(|s| fit(&s, 19)).unwrap_or_else(|| format!("Track {}", t.number));
            text.draw_shadowed(pix, w, &name, 14.0, lx + 40.0, y, Rgba::WHITE.alpha(al * a), Align::Left);
            text.draw_shadowed(pix, Weight::Regular, &mmss(t.seconds()), 13.0, lx + 214.0, y, Rgba::WHITE.alpha(al * a * 0.8), Align::Right);
        }
        ui::hints_at(pix, text, &[("I", "Play/Pause"), ("← →", "Skip"), ("III", "Visualiser"), ("Start", "Repeat"), ("II", "Back")], a);
        if fk > 0.0 {
            self.draw_full(pix, text, player, a * fk);
        }
    }

    fn draw_full(&self, pix: &mut Pixmap, text: &mut Text, player: &CdPlayer, a: f32) {
        self.viz.draw(pix, a);
        let (track, secs) = player.position().unwrap_or((self.sel, 0.0));
        let length = player.tracks.get(track).map(|t| t.seconds()).unwrap_or(0.0);
        let number = player.tracks.get(track).map(|t| t.number).unwrap_or(1);
        // a small VFD strip, top left
        let status = if !player.playing() { "STOP" } else if player.paused() { "PAUSE" } else { "PLAY" };
        text.draw(pix, Weight::Light, &format!("{:02}", number), 26.0, 40.0, 52.0, VFD.alpha(a), Align::Left);
        text.draw(pix, Weight::Light, &format!("{}  /  {}", mmss(secs), mmss(length)), 15.0, 84.0, 52.0, VFD.alpha(0.85 * a), Align::Left);
        text.draw(pix, Weight::Medium, status, 9.0, 84.0, 34.0, VFD.alpha(0.7 * a), Align::Left);
        if let Some(title) = player.title(track) {
            text.draw_shadowed(pix, Weight::Regular, &title, 13.0, 40.0, 74.0, Rgba::WHITE.alpha(0.75 * a), Align::Left);
        }
        let la = (self.label / 0.5).min(1.0) * a;
        if la > 0.0 {
            text.draw_shadowed(pix, Weight::SemiBold, self.viz.mode.name(), 18.0, 600.0, 52.0, Rgba::WHITE.alpha(la), Align::Right);
            text.draw(pix, Weight::Regular, "III or ↑↓ change   II back", 11.0, 600.0, 70.0, Rgba::WHITE.alpha(0.6 * la), Align::Right);
        }
    }
}
