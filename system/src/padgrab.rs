//! Taking the controllers away from a PC game while the console's menu is
//! over it. Every gamepad is grabbed (EVIOCGRAB), so the game sees nothing,
//! and read here directly; letting go hands them straight back.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;

use crate::input::Action;

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const BTN_SOUTH: u16 = 0x130;
const BTN_EAST: u16 = 0x131;
const BTN_NORTH: u16 = 0x133;
const BTN_WEST: u16 = 0x134;
const BTN_START: u16 = 0x13b;
const BTN_MODE: u16 = 0x13c;
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_DOWN: u16 = 0x221;
const BTN_DPAD_LEFT: u16 = 0x222;
const BTN_DPAD_RIGHT: u16 = 0x223;
const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

// _IOW('E', 0x90, int)
const EVIOCGRAB: libc::c_ulong = 0x4004_4590;
// _IOC(_IOC_READ, 'E', 0x20 + EV_KEY, KEY_MAX/8 + 1)
const EVIOCGBIT_KEY: libc::c_ulong = 0x8060_4521;

#[repr(C)]
#[derive(Default)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

fn eviocgabs(abs: u16) -> libc::c_ulong {
    // _IOR('E', 0x40 + abs, struct input_absinfo)
    0x8018_4540 + abs as libc::c_ulong
}

struct Pad {
    file: File,
    /// Left stick range per axis (min, max), and which way it last pointed.
    range: [(i32, i32); 2],
    stick: [i8; 2],
}

pub struct PadGrab {
    pads: Vec<Pad>,
    pub swap_buttons: bool,
}

fn is_gamepad(f: &File) -> bool {
    let mut bits = [0u8; 96];
    // SAFETY: the kernel writes at most 96 bytes of key bits into our buffer.
    if unsafe { libc::ioctl(f.as_raw_fd(), EVIOCGBIT_KEY as _, bits.as_mut_ptr()) } < 0 {
        return false;
    }
    let has = |code: u16| bits[(code / 8) as usize] & (1 << (code % 8)) != 0;
    has(BTN_SOUTH) || has(0x120) // gamepad, or an old-style joystick trigger
}

impl PadGrab {
    /// Grab every gamepad that can be opened. Returns None if there are none.
    pub fn grab() -> Option<PadGrab> {
        let mut pads = Vec::new();
        let rd = std::fs::read_dir("/dev/input").ok()?;
        for e in rd.flatten() {
            let p = e.path();
            if !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("event")) {
                continue;
            }
            let Ok(file) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(&p) else { continue };
            if !is_gamepad(&file) {
                continue;
            }
            // SAFETY: integer argument ioctl on an evdev fd we own.
            if unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGRAB as _, 1 as libc::c_int) } != 0 {
                continue;
            }
            let mut range = [(-32768, 32767); 2];
            for (i, axis) in [ABS_X, ABS_Y].into_iter().enumerate() {
                let mut info = AbsInfo::default();
                // SAFETY: the kernel fills an input_absinfo we own.
                if unsafe { libc::ioctl(file.as_raw_fd(), eviocgabs(axis) as _, &mut info as *mut AbsInfo) } == 0 && info.maximum > info.minimum {
                    range[i] = (info.minimum, info.maximum);
                }
            }
            pads.push(Pad { file, range, stick: [0, 0] });
        }
        (!pads.is_empty()).then_some(PadGrab { pads, swap_buttons: false })
    }

    /// Menu actions from the grabbed pads since the last call.
    pub fn poll(&mut self) -> Vec<Action> {
        let mut out = Vec::new();
        let swap = self.swap_buttons;
        for pad in &mut self.pads {
            let mut buf = [0u8; 24 * 64];
            loop {
                let n = match pad.file.read(&mut buf) {
                    Ok(n) if n > 0 => n,
                    _ => break,
                };
                for ev in buf[..n].chunks_exact(24) {
                    let kind = u16::from_ne_bytes([ev[16], ev[17]]);
                    let code = u16::from_ne_bytes([ev[18], ev[19]]);
                    let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
                    match kind {
                        EV_KEY if value == 1 => {
                            let a = match code {
                                BTN_SOUTH => Some(if swap { Action::Back } else { Action::Confirm }),
                                BTN_EAST => Some(if swap { Action::Confirm } else { Action::Back }),
                                BTN_NORTH | BTN_WEST => Some(Action::Alt),
                                BTN_START => Some(Action::Start),
                                BTN_MODE => Some(Action::Home),
                                BTN_DPAD_UP => Some(Action::Up),
                                BTN_DPAD_DOWN => Some(Action::Down),
                                BTN_DPAD_LEFT => Some(Action::Left),
                                BTN_DPAD_RIGHT => Some(Action::Right),
                                _ => None,
                            };
                            out.extend(a);
                        }
                        EV_ABS if code == ABS_HAT0X && value != 0 => out.push(if value < 0 { Action::Left } else { Action::Right }),
                        EV_ABS if code == ABS_HAT0Y && value != 0 => out.push(if value < 0 { Action::Up } else { Action::Down }),
                        EV_ABS if code == ABS_X || code == ABS_Y => {
                            let i = code as usize;
                            let (lo, hi) = pad.range[i];
                            let v = (value - lo) as f32 / (hi - lo).max(1) as f32 * 2.0 - 1.0;
                            let dir: i8 = if v > 0.6 { 1 } else if v < -0.6 { -1 } else { 0 };
                            if dir != pad.stick[i] && dir != 0 {
                                out.push(match (i, dir) {
                                    (0, -1) => Action::Left,
                                    (0, _) => Action::Right,
                                    (_, -1) => Action::Up,
                                    _ => Action::Down,
                                });
                            }
                            pad.stick[i] = dir;
                        }
                        _ => {}
                    }
                }
            }
        }
        out
    }
}

impl Drop for PadGrab {
    fn drop(&mut self) {
        for p in &self.pads {
            // SAFETY: as in grab().
            unsafe { libc::ioctl(p.file.as_raw_fd(), EVIOCGRAB as _, 0 as libc::c_int) };
        }
    }
}
