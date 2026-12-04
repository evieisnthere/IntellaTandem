//! The Intella Store: the catalogue on the left, the focused game on the
//! right, downloads running in the background (they carry on when the store
//! is closed, but not while a game is running: the console has one CPU).

use tiny_skia::Pixmap;

use crate::art::{self, Art};
use crate::audio::Audio;
use crate::config::Console;
use crate::gfx::{self, fill_rounded, Align, Rgba, Text, Weight};
use crate::input::Action;
use crate::store::{self, CatState, Catalogue, DlState, Download, Installed, Listing};
use crate::ui::{self, smooth, Dialog, DialogEvent};

/// What each dialog button does.
#[derive(Clone, Copy)]
enum Do {
    Nothing,
    Download(usize),
    AskDelete(usize),
    Delete(usize),
}

pub struct StoreScreen {
    cat: Catalogue,
    arts: Vec<Option<Art>>,
    sel: usize,
    appear: f32,
    t: f32,
    dialog: Option<(Dialog, Vec<Do>)>,
    pub closed: bool,
    /// Set when the installed games changed (the menu needs rebuilding).
    pub changed: bool,
}

const ROW: f32 = 64.0;
const TOP: f32 = 150.0;

impl StoreScreen {
    pub fn new(console: &Console) -> StoreScreen {
        StoreScreen {
            cat: Catalogue::load(console.store_repos.clone()),
            arts: Vec::new(),
            sel: 0,
            appear: 0.0,
            t: 0.0,
            dialog: None,
            closed: false,
            changed: false,
        }
    }

    fn listings(&self) -> &[Listing] {
        match &self.cat.state {
            CatState::Ready(l) => l,
            _ => &[],
        }
    }

    pub fn tick(&mut self, dt: f32) {
        self.appear = (self.appear + dt / 0.25).min(1.0);
        self.t += dt;
        self.cat.tick();
        if self.arts.is_empty() {
            if let CatState::Ready(l) = &self.cat.state {
                self.arts = l.iter().map(|g| g.art.as_ref().map(art::tile)).collect();
            }
        }
        if let Some((d, _)) = &mut self.dialog {
            d.tick(dt);
        }
    }

    pub fn handle(&mut self, a: Action, console: &Console, installed: &[Installed], downloads: &mut Vec<Download>, audio: &Audio) {
        if let Some((d, dos)) = &mut self.dialog {
            if let Some(ev) = d.handle(a, audio) {
                let what = match ev {
                    DialogEvent::Chose(k) => dos.get(k).copied().unwrap_or(Do::Nothing),
                    DialogEvent::Cancel => Do::Nothing,
                };
                self.dialog = None;
                self.act(what, console, installed, downloads, audio);
            }
            return;
        }
        let n = self.listings().len();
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
            Action::Click(_, y) => {
                let i = ((y as f32 - TOP + 20.0) / ROW + self.scroll(n)).floor();
                if i >= 0.0 && (i as usize) < n {
                    if self.sel == i as usize {
                        self.confirm(console, installed, downloads, audio);
                    } else {
                        self.sel = i as usize;
                        ui::tick(audio, self.sel);
                    }
                }
            }
            Action::Confirm => self.confirm(console, installed, downloads, audio),
            Action::Back => {
                ui::close_sound(audio);
                self.closed = true;
            }
            _ => {}
        }
    }

    fn act(&mut self, what: Do, console: &Console, installed: &[Installed], downloads: &mut Vec<Download>, audio: &Audio) {
        match what {
            Do::Nothing => {}
            Do::Download(i) => {
                if let (Some(l), Some(m)) = (self.listings().get(i), store::drive(console)) {
                    downloads.retain(|d| d.entry.id != l.entry.id);
                    downloads.push(Download::start(l, m, console.net_profile.bytes_per_sec()));
                    ui::confirm_sound(audio);
                }
            }
            Do::AskDelete(i) => {
                let Some(l) = self.listings().get(i) else { return };
                let Some(g) = installed.iter().find(|g| g.entry.id == l.entry.id) else { return };
                let title = format!("Delete {}?", g.entry.title);
                let line = format!("This frees {} on the {}. Saved data is kept.",
                                   store::size_text(g.entry.installed_size.max(g.entry.size)), store::drive_name(g.medium));
                self.dialog = Some((Dialog::new(&title, &[&line], &["Delete", "Cancel"]).default_last(), vec![Do::Delete(i), Do::Nothing]));
                ui::open_sound(audio);
            }
            Do::Delete(i) => {
                if let Some(g) = self.listings().get(i).and_then(|l| installed.iter().find(|g| g.entry.id == l.entry.id)) {
                    let _ = store::uninstall(g);
                    downloads.retain(|d| d.entry.id != g.entry.id);
                    self.changed = true;
                }
            }
        }
    }

    fn confirm(&mut self, console: &Console, installed: &[Installed], downloads: &[Download], audio: &Audio) {
        let Some(l) = self.listings().get(self.sel) else {
            ui::thud(audio);
            return;
        };
        let e = l.entry.clone();
        let i = self.sel;
        let have = installed.iter().find(|g| g.entry.id == e.id);
        let busy = downloads.iter().any(|d| d.entry.id == e.id && matches!(d.state, DlState::Downloading | DlState::Installing));
        if busy {
            ui::thud(audio);
            return;
        }
        let (title, line, buttons): (String, String, Vec<(&str, Do)>) = 'ask: {
            if have.is_some_and(|g| g.entry.version == e.version) {
                break 'ask (e.title.clone(), "Installed. Play it from the Games menu.".into(),
                            vec![("OK", Do::Nothing), ("Delete", Do::AskDelete(i))]);
            }
            if e.flag == "disc" {
                break 'ask (e.title.clone(), "This game is only sold on disc.".into(), vec![("OK", Do::Nothing)]);
            }
            let need = e.installed_size.max(e.size);
            let medium = store::drive(console);
            let reclaim = have.map(|g| g.entry.installed_size.max(g.entry.size)).unwrap_or(0);
            if medium.is_none() {
                break 'ask (e.title.clone(), "Fit the HDD module in Bay B to download games.".into(), vec![("OK", Do::Nothing)]);
            }
            if need > store::free(console) + reclaim {
                let line = if medium == Some(crate::runtime::conduit::Medium::Cache) {
                    format!("It needs {}; the Network module's drive has {} free.", store::size_text(need), store::size_text(store::free(console)))
                } else {
                    format!("It needs {} and the drive has {} free.", store::size_text(need), store::size_text(store::free(console)))
                };
                break 'ask ("Not enough space".into(), line, vec![("OK", Do::Nothing)]);
            }
            let secs = e.size as f64 / console.net_profile.bytes_per_sec();
            let line = format!("{} · {} on {}", store::size_text(e.size), store::time_text(secs), console.net_profile.label());
            if have.is_some() {
                (format!("Update {}?", e.title), line, vec![("Update", Do::Download(i)), ("Delete", Do::AskDelete(i)), ("Cancel", Do::Nothing)])
            } else {
                (format!("Download {}?", e.title), line, vec![("Download", Do::Download(i)), ("Cancel", Do::Nothing)])
            }
        };
        let names: Vec<&str> = buttons.iter().map(|b| b.0).collect();
        self.dialog = Some((Dialog::new(&title, &[&line], &names), buttons.iter().map(|b| b.1).collect()));
        ui::open_sound(audio);
    }

    fn scroll(&self, n: usize) -> f32 {
        (self.sel as f32 - 2.0).clamp(0.0, (n as f32 - 4.0).max(0.0))
    }

    pub fn draw(&self, pix: &mut Pixmap, text: &mut Text, console: &Console, installed: &[Installed], downloads: &[Download]) {
        let a = smooth(self.appear);
        gfx::darken(pix, 1.0 - 0.45 * a);
        let white = Rgba::WHITE;
        text.draw_shadowed(pix, Weight::SemiBold, "Intella Store", 24.0, 56.0, 72.0, white.alpha(a), Align::Left);
        let space = match store::drive(console) {
            Some(m) => format!("{} free on the {}", store::size_text(store::free(console)), store::drive_name(m)),
            None => "No drive for downloads".into(),
        };
        text.draw_shadowed(pix, Weight::Regular, &format!("Connected · {}  ·  {}", console.net_profile.label(), space), 13.0, 56.0, 94.0,
                           white.alpha(0.65 * a), Align::Left);

        match &self.cat.state {
            CatState::Loading => {
                let dots = ".".repeat(1 + (self.t * 3.0) as usize % 3);
                text.draw_shadowed(pix, Weight::Regular, &format!("Connecting to the store{}", dots), 15.0, 56.0, 170.0, white.alpha(0.8 * a), Align::Left);
            }
            CatState::Failed(e) => {
                text.draw_shadowed(pix, Weight::SemiBold, "The store can't be reached", 16.0, 56.0, 170.0, white.alpha(a), Align::Left);
                text.draw_shadowed(pix, Weight::Regular, e, 13.0, 56.0, 192.0, Rgba(255, 190, 120, 255).alpha(a), Align::Left);
                text.draw_shadowed(pix, Weight::Regular, "Check Network Settings, then open the store again.", 13.0, 56.0, 212.0,
                                   white.alpha(0.6 * a), Align::Left);
            }
            CatState::Ready(list) if list.is_empty() => {
                text.draw_shadowed(pix, Weight::Regular, "No games in the store yet.", 15.0, 56.0, 170.0, white.alpha(0.8 * a), Align::Left);
            }
            CatState::Ready(list) => self.draw_list(pix, text, list, installed, downloads, a, console),
        }
        ui::hints_at(pix, text, &[("I", "Select"), ("II", "Back")], a);
        if let Some((d, _)) = &self.dialog {
            d.draw(pix, text);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_list(&self, pix: &mut Pixmap, text: &mut Text, list: &[Listing], installed: &[Installed], downloads: &[Download], a: f32, console: &Console) {
        let white = Rgba::WHITE;
        let scroll = self.scroll(list.len());
        for (i, l) in list.iter().enumerate() {
            let y = TOP + (i as f32 - scroll) * ROW;
            if !(TOP - 30.0..=420.0).contains(&y) {
                continue;
            }
            let f = i == self.sel;
            if f {
                ui::band(pix, 44.0, y - 28.0, 268.0, ROW - 4.0, a);
            }
            match self.arts.get(i).and_then(|x| x.as_ref()) {
                Some(art) => art::draw_tile(pix, art, 52.0, y - 24.0, 48.0, 48.0, a, if f { 1.0 } else { 0.0 }),
                None => fill_rounded(pix, 52.0, y - 24.0, 48.0, 48.0, 6.0, white.alpha(0.12 * a)),
            }
            let al = if f { 1.0 } else { 0.72 };
            text.draw_shadowed(pix, if f { Weight::SemiBold } else { Weight::Regular }, &l.entry.title, 15.0, 112.0, y - 4.0, white.alpha(al * a), Align::Left);
            let status = status(l, installed, downloads);
            let sub = format!("{} · {}", if l.entry.genre.is_empty() { "Game" } else { &l.entry.genre }, status.0);
            text.draw_shadowed(pix, Weight::Regular, &sub, 11.5, 112.0, y + 14.0, status.1.alpha(al * a), Align::Left);
            if let Some(d) = downloads.iter().find(|d| d.entry.id == l.entry.id && d.state == DlState::Downloading) {
                gfx::fill_rect(pix, 112.0, y + 20.0, 180.0, 2.0, white.alpha(0.2 * a));
                gfx::fill_rect(pix, 112.0, y + 20.0, 180.0 * d.progress(), 2.0, crate::cdscreen::VFD.alpha(a));
            }
        }

        // the focused game
        let Some(l) = list.get(self.sel) else { return };
        let e = &l.entry;
        let x = 330.0;
        if let Some(art) = self.arts.get(self.sel).and_then(|x| x.as_ref()) {
            art::draw_tile(pix, art, x, 122.0, 108.0, 108.0, a, 1.0);
        }
        let tx = x + 122.0;
        text.draw_shadowed(pix, Weight::SemiBold, &e.title, 18.0, tx, 140.0, white.alpha(a), Align::Left);
        let by = [e.publisher.clone(), if e.year > 0 { e.year.to_string() } else { String::new() }]
            .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
        text.draw_shadowed(pix, Weight::Regular, &by, 12.0, tx, 160.0, white.alpha(0.7 * a), Align::Left);
        let flag = match e.flag.as_str() {
            "store" => "Store exclusive",
            "disc" => "Disc only",
            _ => "On disc and in the store",
        };
        text.draw_shadowed(pix, Weight::Regular, flag, 12.0, tx, 178.0, crate::cdscreen::VFD.alpha(0.9 * a), Align::Left);
        let secs = e.size as f64 / console.net_profile.bytes_per_sec();
        text.draw_shadowed(pix, Weight::Regular, &format!("{}  ·  {}", store::size_text(e.size), store::time_text(secs)), 12.0, tx, 196.0,
                           white.alpha(0.7 * a), Align::Left);
        text.draw_shadowed(pix, Weight::Regular, &format!("Version {}", e.version), 12.0, tx, 214.0, white.alpha(0.5 * a), Align::Left);
        // the blurb, wrapped
        let mut y = 272.0;
        let mut line = String::new();
        for w in e.blurb.split_whitespace() {
            let trial = if line.is_empty() { w.to_string() } else { format!("{} {}", line, w) };
            if text.measure(Weight::Regular, &trial, 13.0) > 250.0 && !line.is_empty() {
                text.draw_shadowed(pix, Weight::Regular, &line, 13.0, x, y, white.alpha(0.85 * a), Align::Left);
                y += 19.0;
                line = w.to_string();
            } else {
                line = trial;
            }
        }
        if !line.is_empty() {
            text.draw_shadowed(pix, Weight::Regular, &line, 13.0, x, y, white.alpha(0.85 * a), Align::Left);
        }
        if let Some(d) = downloads.iter().find(|d| d.entry.id == e.id) {
            let msg = match &d.state {
                DlState::Downloading => format!("Downloading · {:.0}% · {} left", d.progress() * 100.0, store::time_text(d.remaining()).replace("about ", "")),
                DlState::Installing => "Installing…".into(),
                DlState::Done => "Installed".into(),
                DlState::Failed(err) => format!("Download failed: {}", err),
            };
            text.draw_shadowed(pix, Weight::Medium, &msg, 13.0, x, 380.0, white.alpha(a), Align::Left);
        }
        if !self.cat.problems.is_empty() {
            let (repo, err) = &self.cat.problems[0];
            text.draw_shadowed(pix, Weight::Regular, &format!("{}: {}", repo, err), 11.0, 56.0, 440.0, Rgba(255, 190, 120, 255).alpha(0.8 * a), Align::Left);
        }
    }
}

fn status(l: &Listing, installed: &[Installed], downloads: &[Download]) -> (String, Rgba) {
    let white = Rgba::WHITE;
    if let Some(d) = downloads.iter().find(|d| d.entry.id == l.entry.id) {
        match &d.state {
            DlState::Downloading => return (format!("Downloading {:.0}%", d.progress() * 100.0), crate::cdscreen::VFD),
            DlState::Installing => return ("Installing…".into(), crate::cdscreen::VFD),
            DlState::Failed(_) => return ("Download failed".into(), Rgba(255, 190, 120, 255)),
            DlState::Done => {}
        }
    }
    match installed.iter().find(|g| g.entry.id == l.entry.id) {
        Some(g) if g.entry.version != l.entry.version => (format!("Update to {}", l.entry.version), crate::cdscreen::VFD),
        Some(_) => ("Installed".into(), white),
        None if l.entry.flag == "disc" => ("Disc only".into(), white),
        None => (store::size_text(l.entry.size), white),
    }
}
