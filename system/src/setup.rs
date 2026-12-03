//! First-boot setup, run the first time the console is switched on (and
//! again from System Settings): hardware check, language, video cable with a
//! test card, the clock, and the first profile.

use tiny_skia::Pixmap;

use crate::art::{self, Placeholder};
use crate::audio::{Audio, Tone, SCALE};
use crate::config::{BayB, Console, Language, Model, Signal};
use crate::gfx::{self, Align, Rgba, Text, Weight};
use crate::home::background;
use crate::input::Action;
use crate::pages::{offset_label, test_card};
use crate::profiles::{self, Profile, AVATARS, COLOURS};
use crate::ui::{self, smooth, List, ListEvent, Osk, OskEvent, Row};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Hardware,
    Language,
    Cable,
    TestCard,
    Clock,
    Name,
    Avatar,
    Colour,
    Done,
}

pub struct Setup {
    step: Step,
    t: f32,
    list: Option<List>,
    osk: Option<Osk>,
    name: String,
    avatar: u8,
    colour: u8,
    /// Make a profile at the end (no profile signed in yet).
    make_profile: bool,
    /// Only the profile steps (first boot already done, but no profiles).
    profile_only: bool,
    checks: Vec<(String, String)>,
    pub finished: Option<Option<Profile>>,
}

const SIGNALS: [Signal; 4] = [Signal::Composite, Signal::SVideo, Signal::Component, Signal::Digital];

impl Setup {
    pub fn new(console: &Console, make_profile: bool, profile_only: bool) -> Setup {
        let key = if profiles::intella_key().is_some() { "Key inserted" } else { "Empty" };
        let checks = vec![
            ("Processor".into(), "Intella C7, 1.0 GHz".into()),
            ("Graphics".into(), "Intella Lumen, 250 MHz".into()),
            ("Memory".into(), "64 MB unified DDR".into()),
            ("Bay A".into(), "6x DVD-ROM".into()),
            ("Bay B".into(), console.bay_b.name().into()),
            ("Network".into(), if console.model == Model::TandemSlim { "Built-in Ethernet" }
                                else if console.bay_b == BayB::Network { "Network module" } else { "None" }.into()),
            ("Controller ports".into(), "4".into()),
            ("Intella Key slot".into(), key.into()),
        ];
        let mut s = Setup {
            step: Step::Hardware,
            t: 0.0,
            list: None,
            osk: None,
            name: String::new(),
            avatar: 0,
            colour: 0,
            make_profile,
            profile_only,
            checks,
            finished: None,
        };
        if profile_only {
            s.go(Step::Name, console);
        }
        s
    }

    pub fn text_entry(&self) -> bool {
        self.osk.is_some()
    }

    fn steps(&self) -> (usize, usize) {
        let order: &[Step] = if self.profile_only {
            &[Step::Name, Step::Avatar, Step::Colour, Step::Done]
        } else if self.make_profile {
            &[Step::Hardware, Step::Language, Step::Cable, Step::Clock, Step::Name, Step::Avatar, Step::Colour, Step::Done]
        } else {
            &[Step::Hardware, Step::Language, Step::Cable, Step::Clock, Step::Done]
        };
        let step = if self.step == Step::TestCard { Step::Cable } else { self.step };
        (order.iter().position(|s| *s == step).unwrap_or(0) + 1, order.len())
    }

    fn go(&mut self, step: Step, console: &Console) {
        self.step = step;
        self.t = 0.0;
        self.osk = None;
        self.list = match step {
            Step::Language => Some(List::new("Choose a language", None, vec![
                Row::button(1, "English (UK)", ""),
                Row::button(2, "English (US)", ""),
            ])),
            Step::Cable => {
                let mut l = List::new("Which cable connects your TV?", None,
                                      SIGNALS.iter().enumerate().map(|(i, s)| Row::button(i as u32 + 1, s.name(), "")).collect())
                    .with_note("The picture changes as you move through the list.");
                l.sel = SIGNALS.iter().position(|s| *s == console.signal).unwrap_or(2);
                Some(l)
            }
            Step::Clock => {
                let now = console.now();
                let offsets: Vec<String> = (-12..=12).map(|h| offset_label(h * 60)).collect();
                let refs: Vec<&str> = offsets.iter().map(String::as_str).collect();
                let mut l = List::new("Date and time", None, vec![
                    Row::info("Date", &console.date_string(now)),
                    Row::info("Time", &console.time_string(now)),
                    Row::choice(1, "Clock", &["24-hour", "12-hour"], if console.clock_24h { 0 } else { 1 }),
                    Row::choice(2, "Adjust clock", &refs, (console.clock_offset_min / 60 + 12).clamp(0, 24) as usize),
                    Row::button(3, "Continue", ""),
                ]).with_note("The console takes its time from this computer.");
                l.sel = 4;
                Some(l)
            }
            Step::Name => {
                self.osk = Some(Osk::new("Choose a profile name", &self.name, 16));
                None
            }
            Step::Avatar => {
                let mut l = List::new("Choose an avatar", Some(art::avatar(self.avatar, COLOURS[self.colour as usize].1)),
                                      AVATARS.iter().enumerate().map(|(i, a)| Row::button(i as u32 + 1, a, "")).collect());
                l.sel = self.avatar as usize;
                Some(l)
            }
            Step::Colour => {
                let mut l = List::new("Choose a colour", Some(art::avatar(self.avatar, COLOURS[self.colour as usize].1)),
                                      COLOURS.iter().enumerate().map(|(i, c)| Row::button(i as u32 + 1, c.0, "")).collect());
                l.sel = self.colour as usize;
                Some(l)
            }
            _ => None,
        };
    }

    fn next_after(&self, step: Step) -> Step {
        match step {
            Step::Hardware => Step::Language,
            Step::Language => Step::Cable,
            Step::Cable => Step::TestCard,
            Step::TestCard => Step::Clock,
            Step::Clock if self.make_profile => Step::Name,
            Step::Clock => Step::Done,
            Step::Name => Step::Avatar,
            Step::Avatar => Step::Colour,
            _ => Step::Done,
        }
    }

    pub fn update(&mut self, dt: f32, actions: &[Action], console: &mut Console, audio: &Audio) {
        let before = self.t;
        self.t += dt;
        if let Some(l) = &mut self.list {
            l.tick(dt);
        }
        if let Some(o) = &mut self.osk {
            o.tick(dt);
        }
        // The hardware check ticks each line off with a soft beep.
        if self.step == Step::Hardware {
            for i in 0..self.checks.len() {
                let at = 0.6 + i as f32 * 0.32;
                if before < at && self.t >= at {
                    audio.note(SCALE[5 + i % 5] * 2.0, 0.05, Tone::Tick);
                }
            }
            let done_at = 0.6 + self.checks.len() as f32 * 0.32;
            if before < done_at && self.t >= done_at {
                ui::confirm_sound(audio);
            }
        }
        for &a in actions {
            let step = self.step;
            match step {
                Step::Hardware | Step::TestCard | Step::Done => {
                    let ready = step != Step::Hardware || self.t > 0.6 + self.checks.len() as f32 * 0.32;
                    match a {
                        Action::Confirm | Action::Click(..) if ready => {
                            ui::open_sound(audio);
                            if step == Step::Done {
                                self.finish(console);
                            } else {
                                let n = self.next_after(step);
                                self.go(n, console);
                            }
                        }
                        Action::Back if step == Step::TestCard => {
                            ui::close_sound(audio);
                            self.go(Step::Cable, console);
                        }
                        _ => {}
                    }
                }
                Step::Name => {
                    let Some(osk) = &mut self.osk else { continue };
                    match osk.handle(a, audio) {
                        Some(OskEvent::Done(t)) => {
                            self.name = t;
                            self.go(Step::Avatar, console);
                        }
                        Some(OskEvent::Cancel) if !self.profile_only => self.go(Step::Clock, console),
                        _ => {}
                    }
                }
                _ => {
                    let Some(list) = &mut self.list else { continue };
                    let ev = list.handle(a, audio);
                    let sel = list.selected_id().unwrap_or(1) as usize - 1;
                    // live previews
                    match step {
                        Step::Cable => console.signal = SIGNALS[sel.min(3)],
                        Step::Avatar => self.avatar = sel as u8,
                        Step::Colour => self.colour = sel as u8,
                        _ => {}
                    }
                    if matches!(step, Step::Avatar | Step::Colour) {
                        list.icon = Some(art::avatar(self.avatar, COLOURS[self.colour as usize % COLOURS.len()].1));
                    }
                    match ev {
                        Some(ListEvent::Pressed(id)) => {
                            match (step, id) {
                                (Step::Language, 1) => console.language = Language::EnglishUk,
                                (Step::Language, _) => console.language = Language::EnglishUs,
                                _ => {}
                            }
                            if step == Step::Clock && id != 3 {
                                continue;
                            }
                            let n = self.next_after(step);
                            self.go(n, console);
                        }
                        Some(ListEvent::Chosen(id, i)) | Some(ListEvent::Preview(id, i)) | Some(ListEvent::Cancelled(id, i))
                            if step == Step::Clock =>
                        {
                            if id == 1 {
                                console.clock_24h = i == 0;
                            } else {
                                console.clock_offset_min = (i as i32 - 12) * 60;
                            }
                            // refresh the shown time
                            let now = console.now();
                            if let Some(l) = &mut self.list {
                                l.rows[0].value = console.date_string(now);
                                l.rows[1].value = console.time_string(now);
                            }
                        }
                        Some(ListEvent::Back) => {
                            let prev = match step {
                                Step::Language => Step::Hardware,
                                Step::Cable => Step::Language,
                                Step::Clock => Step::Cable,
                                Step::Avatar => Step::Name,
                                Step::Colour => Step::Avatar,
                                s => s,
                            };
                            if prev != step && !(self.profile_only && prev == Step::Hardware) {
                                self.go(prev, console);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn finish(&mut self, console: &mut Console) {
        console.first_boot_done = true;
        let profile = if self.make_profile {
            let p = Profile::create(&self.name, self.avatar, self.colour);
            console.last_profile = Some(p.id.clone());
            Some(p)
        } else {
            None
        };
        console.save();
        self.finished = Some(profile);
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text, hour: f32, time: f32) {
        if self.step == Step::TestCard {
            test_card(pix, text);
            ui::hints_at(pix, text, &[("I", "Looks right"), ("II", "Choose again")], 1.0);
            return;
        }
        background(pix, hour, time, None);
        let (n, total) = self.steps();
        let a = smooth(self.t / 0.3);
        text.draw_shadowed(pix, Weight::Medium, &format!("SETUP  ·  {n} OF {total}"), 11.0, 122.0, 44.0,
                           Rgba(170, 196, 240, 255).alpha(a), Align::Left);
        for i in 0..total {
            let x = 604.0 - (total - i) as f32 * 14.0;
            if let Some(c) = gfx::circle(x, 40.0, 3.0) {
                gfx::fill_path(pix, &c, Rgba::WHITE.alpha(if i < n { 0.9 } else { 0.25 }));
            }
        }
        match self.step {
            Step::Hardware => {
                art::draw_tile(pix, &art::placeholder(Placeholder::Hardware), 50.0, 44.0, 56.0, 56.0, a, 0.6);
                text.draw_shadowed(pix, Weight::SemiBold, "Welcome to Intella Tandem", 24.0, 122.0, 82.0, Rgba::WHITE.alpha(a), Align::Left);
                text.draw_shadowed(pix, Weight::Regular, "Checking the hardware…", 14.0, 122.0, 108.0, Rgba::WHITE.alpha(0.7 * a), Align::Left);
                for (i, (k, v)) in self.checks.iter().enumerate() {
                    let at = 0.6 + i as f32 * 0.32;
                    let la = smooth((self.t - at + 0.15) / 0.2);
                    if la <= 0.0 {
                        continue;
                    }
                    let y = 150.0 + i as f32 * 28.0;
                    text.draw_shadowed(pix, Weight::Regular, k, 15.0, 122.0, y, Rgba::WHITE.alpha(0.75 * la), Align::Left);
                    text.draw_shadowed(pix, Weight::Regular, v, 14.0, 520.0, y, Rgba::WHITE.alpha(0.9 * la), Align::Right);
                    // tick mark
                    gfx::line(pix, 548.0, y - 5.0, 553.0, y, Rgba(120, 220, 150, 255).alpha(la), 2.0);
                    gfx::line(pix, 553.0, y, 563.0, y - 11.0, Rgba(120, 220, 150, 255).alpha(la), 2.0);
                }
                if self.t > 0.6 + self.checks.len() as f32 * 0.32 {
                    ui::hints_at(pix, text, &[("I", "Continue")], smooth((self.t - 3.2) / 0.3));
                }
            }
            Step::Done => {
                art::draw_tile(pix, &art::avatar(self.avatar, COLOURS[self.colour as usize % 8].1), 50.0, 44.0, 56.0, 56.0, a, 0.6);
                let title = if self.make_profile { format!("Welcome, {}", self.name) } else { "Setup complete".into() };
                text.draw_shadowed(pix, Weight::SemiBold, &title, 24.0, 122.0, 82.0, Rgba::WHITE.alpha(a), Align::Left);
                let lines = [
                    "Your Tandem is ready.",
                    "",
                    "Press Home (or the guide button) at any time for the quick menu:",
                    "switch profile, restart or power off.",
                    "Settings live in the System category.",
                ];
                for (i, l) in lines.iter().enumerate() {
                    text.draw_shadowed(pix, Weight::Regular, l, 14.0, 122.0, 140.0 + i as f32 * 24.0, Rgba::WHITE.alpha(0.8 * a), Align::Left);
                }
                ui::hints_at(pix, text, &[("I", "Start")], a);
            }
            _ => {
                if let Some(l) = &self.list {
                    l.draw(pix, text);
                    let back = !(self.profile_only && self.step == Step::Name);
                    let hints: &[(&str, &str)] = if back { &[("I", "Select"), ("II", "Back")] } else { &[("I", "Select")] };
                    ui::hints_at(pix, text, hints, 1.0);
                }
                if let Some(o) = &self.osk {
                    o.draw(pix, text);
                }
            }
        }
    }
}
