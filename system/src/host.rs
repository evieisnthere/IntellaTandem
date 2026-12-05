//! Running the console as the whole screen of a PC, with the PC's own games
//! inside it.
//!
//! When gamescope (Valve's micro-compositor, the one SteamOS runs on) is
//! installed, the console starts itself inside a gamescope session: fullscreen
//! on a desktop, or as the whole session on a dedicated machine. Games it
//! launches are then windows in that session, at full speed, and never drop
//! you out to the desktop. The console's own window changes role the way
//! Steam's overlay does in SteamOS:
//!
//! * `Screen`: nothing is playing; it's an ordinary window and has the screen.
//! * `Hidden`: a game is playing; the window becomes an overlay (`STEAM_OVERLAY`)
//!   at zero opacity, and the game has the screen, keyboard and mouse.
//! * `Menu`: the Home button was pressed in a game; the overlay shows (with
//!   transparent pixels where the game shows through) and takes input
//!   (`STEAM_INPUT_FOCUS`).
//!
//! Without gamescope, PC games open in their own windows on the desktop.

use std::path::PathBuf;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, PropMode};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// Inside a gamescope session (gamescope sets this for its clients).
pub fn inside_gamescope() -> bool {
    std::env::var_os("GAMESCOPE_WAYLAND_DISPLAY").is_some()
}

fn gamescope() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join("gamescope")).find(|p| p.is_file())
}

/// Start again inside gamescope if it's installed and we aren't already.
/// Only returns if it doesn't (no gamescope, asked not to, or a tool mode).
pub fn maybe_reexec(args: &[String]) {
    const SKIP: [&str; 8] = ["--windowed", "--capture", "--no-gamescope", "--list-shelf", "--identify", "--help", "-h", "--bay-a-probe"];
    if inside_gamescope() || std::env::var_os("TANDEM_NO_GAMESCOPE").is_some() || args.iter().skip(1).any(|a| SKIP.contains(&a.as_str())) {
        return;
    }
    let Some(gs) = gamescope() else { return };
    // the AppImage itself if we are one (its mount goes when we're replaced)
    let me = std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok());
    let Some(me) = me else { return };
    use std::os::unix::process::CommandExt;
    let mut cmd = std::process::Command::new(&gs);
    // On a desktop: a fullscreen gamescope window. From a TTY or a session
    // file it drives the display itself.
    cmd.arg("-f").arg("--").arg(&me).args(&args[1..]);
    let err = cmd.exec();
    eprintln!("gamescope: couldn't start ({err}); running on the desktop instead");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Screen,
    Hidden,
    Menu,
}

/// The console's window as gamescope sees it.
pub struct Host {
    conn: RustConnection,
    window: u32,
    overlay: u32,
    input_focus: u32,
    opacity: u32,
    pub role: Role,
}

impl Host {
    /// For the X window id of the console's window (only inside gamescope).
    pub fn new(window: u32) -> Option<Host> {
        if !inside_gamescope() {
            return None;
        }
        let (conn, _) = x11rb::connect(None).ok()?;
        let atom = |n: &str| conn.intern_atom(false, n.as_bytes()).ok()?.reply().ok().map(|r| r.atom);
        let (overlay, input_focus, opacity) = (atom("STEAM_OVERLAY")?, atom("STEAM_INPUT_FOCUS")?, atom("_NET_WM_WINDOW_OPACITY")?);
        let mut h = Host { conn, window, overlay, input_focus, opacity, role: Role::Hidden };
        h.set(Role::Screen);
        Some(h)
    }

    pub fn set(&mut self, role: Role) {
        if role == self.role {
            return;
        }
        self.role = role;
        let cardinal = |prop: u32, v: u32| {
            let _ = self.conn.change_property32(PropMode::REPLACE, self.window, prop, AtomEnum::CARDINAL, &[v]);
        };
        match role {
            Role::Screen => {
                let _ = self.conn.delete_property(self.window, self.overlay);
                let _ = self.conn.delete_property(self.window, self.input_focus);
                cardinal(self.opacity, u32::MAX);
            }
            Role::Hidden => {
                cardinal(self.overlay, 1);
                cardinal(self.input_focus, 0);
                cardinal(self.opacity, 0);
            }
            Role::Menu => {
                cardinal(self.overlay, 1);
                cardinal(self.input_focus, 1);
                cardinal(self.opacity, u32::MAX);
            }
        }
        let _ = self.conn.flush();
    }
}

/// Whether a Steam client is running outside this session (a steam:// link
/// would then start the game out there, on the desktop).
pub fn steam_elsewhere() -> bool {
    let ours = std::env::var("DISPLAY").unwrap_or_default();
    let Ok(rd) = std::fs::read_dir("/proc") else { return false };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(comm) = std::fs::read_to_string(p.join("comm")) else { continue };
        if comm.trim() != "steam" {
            continue;
        }
        let Ok(env) = std::fs::read(p.join("environ")) else { continue };
        let display = env
            .split(|&b| b == 0)
            .find_map(|kv| kv.strip_prefix(b"DISPLAY=").map(|v| String::from_utf8_lossy(v).to_string()))
            .unwrap_or_default();
        let in_gamescope = env.split(|&b| b == 0).any(|kv| kv.starts_with(b"GAMESCOPE_WAYLAND_DISPLAY="));
        if !(in_gamescope && display == ours) {
            return true;
        }
    }
    false
}

/// Whether any Steam client is running at all.
pub fn steam_running() -> bool {
    std::fs::read_dir("/proc")
        .map(|rd| rd.flatten().any(|e| std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "steam")))
        .unwrap_or(false)
}
