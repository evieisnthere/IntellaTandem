//! Input: the host keyboard and any gamepad, mapped onto the Tandem pad.
//!
//! Tandem pad -> host:
//!   D-pad / left stick  -> arrows, WASD, gamepad d-pad or left stick
//!   I   (confirm)       -> Enter / Space, gamepad south button
//!   II  (back)          -> Backspace / Escape, gamepad east button
//!   Start               -> Tab, gamepad start
//!   Home (quick menu)   -> Home key or F1, gamepad guide/PS button
//! The host menu (outside the console) is F10, or Select + Start on a pad.
//!
//! Mouse: wheel scrolls lists (shift or a horizontal wheel moves between
//! categories), left click selects or opens what is under the pointer, right
//! click goes back. Pointer positions are in framebuffer pixels (640x480).
//!
//! A PS5 DualSense over Bluetooth appears as a standard gamepad: Cross = I,
//! Circle = II.

use std::time::Instant;

use winit::event::{ElementState, KeyEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Back,
    Start,
    /// The quick menu: power, profiles, notifications.
    Home,
    HostMenu,
    /// A typed character (only while text entry is active).
    Char(char),
    /// Delete the last character (Backspace while text entry is active).
    Erase,
    /// Left click at a framebuffer position.
    Click(i16, i16),
    /// Button III (keyboard C): a screen's extra option, e.g. the CD
    /// player's visualiser.
    Alt,
}

pub struct Input {
    pub queue: Vec<Action>,
    gilrs: Option<gilrs::Gilrs>,
    stick_dir: Option<Action>,
    stick_next: Option<Instant>,
    select_held: bool,
    wheel_acc: f32,
    /// While true, printable keys type text instead of navigating.
    pub text_mode: bool,
    /// Swap I and II (from the console's controller settings).
    pub swap_buttons: bool,
    /// Left stick dead zone, 0..1.
    pub dead_zone: f32,
    /// Controller buttons held on the keyboard (lumen::pad bits).
    keys: u32,
}

impl Input {
    pub fn new(gamepads: bool) -> Input {
        let gilrs = if gamepads {
            match gilrs::Gilrs::new() {
                Ok(g) => Some(g),
                Err(e) => {
                    eprintln!("input: gamepads unavailable ({e})");
                    None
                }
            }
        } else {
            None
        };
        Input { queue: Vec::new(), gilrs, stick_dir: None, stick_next: None, select_held: false, wheel_acc: 0.0,
                text_mode: false, swap_buttons: false, dead_zone: 0.2, keys: 0 }
    }

    pub fn key(&mut self, event: &KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else { return };
        if let Some(bit) = key_button(code) {
            if event.state == ElementState::Pressed {
                self.keys |= bit;
            } else {
                self.keys &= !bit;
            }
        }
        if event.state != ElementState::Pressed {
            return;
        }
        crate::ui::GLYPHS.store(crate::ui::GLYPHS_KEYBOARD, std::sync::atomic::Ordering::Relaxed);
        if self.text_mode {
            let special = match code {
                KeyCode::Backspace => Some(Action::Erase),
                KeyCode::Escape => Some(Action::Back),
                KeyCode::Enter | KeyCode::NumpadEnter => Some(Action::Start),
                KeyCode::ArrowUp => Some(Action::Up),
                KeyCode::ArrowDown => Some(Action::Down),
                KeyCode::ArrowLeft => Some(Action::Left),
                KeyCode::ArrowRight => Some(Action::Right),
                KeyCode::F10 => Some(Action::HostMenu),
                _ => None,
            };
            if let Some(a) = special {
                self.queue.push(a);
                return;
            }
            if let Some(t) = &event.text {
                for ch in t.chars().filter(|c| !c.is_control()) {
                    self.queue.push(Action::Char(ch));
                }
            }
            return;
        }
        let action = match code {
            KeyCode::ArrowUp | KeyCode::KeyW => Action::Up,
            KeyCode::ArrowDown | KeyCode::KeyS => Action::Down,
            KeyCode::ArrowLeft | KeyCode::KeyA => Action::Left,
            KeyCode::ArrowRight | KeyCode::KeyD => Action::Right,
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => Action::Confirm,
            KeyCode::Backspace | KeyCode::Escape => Action::Back,
            KeyCode::Tab => Action::Start,
            KeyCode::KeyC => Action::Alt,
            KeyCode::Home | KeyCode::F1 => Action::Home,
            KeyCode::F10 => Action::HostMenu,
            _ => return,
        };
        // Held keys repeat for navigation only.
        if event.repeat && !matches!(action, Action::Up | Action::Down | Action::Left | Action::Right) {
            return;
        }
        self.queue.push(action);
    }

    /// Poll gamepads; call once per frame.
    pub fn poll(&mut self) {
        let Some(g) = &mut self.gilrs else { return };
        use gilrs::{Axis, Button, EventType};
        while let Some(ev) = g.next_event() {
            match ev.event {
                EventType::ButtonPressed(b, _) => {
                    let pad = g.gamepad(ev.id);
                    let fam = crate::ui::pad_family(pad.name(), pad.vendor_id());
                    crate::ui::GLYPHS.store(fam, std::sync::atomic::Ordering::Relaxed);
                    let a = match b {
                        Button::DPadUp => Some(Action::Up),
                        Button::DPadDown => Some(Action::Down),
                        Button::DPadLeft => Some(Action::Left),
                        Button::DPadRight => Some(Action::Right),
                        Button::South if self.swap_buttons => Some(Action::Back),
                        Button::East if self.swap_buttons => Some(Action::Confirm),
                        Button::South => Some(Action::Confirm),
                        Button::East => Some(Action::Back),
                        Button::West if self.text_mode => Some(Action::Erase),
                        Button::West => Some(Action::Alt),
                        Button::Mode => Some(Action::Home),
                        Button::Start if self.select_held => Some(Action::HostMenu),
                        Button::Start => Some(Action::Start),
                        Button::Select => {
                            self.select_held = true;
                            None
                        }
                        _ => None,
                    };
                    if let Some(a) = a {
                        self.queue.push(a);
                    }
                }
                EventType::ButtonReleased(Button::Select, _) => self.select_held = false,
                _ => {}
            }
        }
        // Left stick as a d-pad with key-repeat timing.
        let mut dir = None;
        for (_, pad) in g.gamepads() {
            let x = pad.value(Axis::LeftStickX);
            let y = pad.value(Axis::LeftStickY);
            let edge = (0.6f32).max(self.dead_zone + 0.25);
            if x.abs() > edge || y.abs() > edge {
                dir = Some(if x.abs() > y.abs() {
                    if x > 0.0 { Action::Right } else { Action::Left }
                } else if y > 0.0 {
                    Action::Up
                } else {
                    Action::Down
                });
            }
        }
        let now = Instant::now();
        match dir {
            None => {
                self.stick_dir = None;
                self.stick_next = None;
            }
            Some(d) if Some(d) != self.stick_dir => {
                self.queue.push(d);
                self.stick_dir = Some(d);
                self.stick_next = Some(now + std::time::Duration::from_millis(380));
            }
            Some(d) => {
                if self.stick_next.is_some_and(|t| now >= t) {
                    self.queue.push(d);
                    self.stick_next = Some(now + std::time::Duration::from_millis(110));
                }
            }
        }
    }

    /// Mouse wheel: `lines` > 0 scrolls up. `horizontal` moves between categories.
    pub fn wheel(&mut self, lines: f32, horizontal: bool) {
        self.wheel_acc += lines;
        while self.wheel_acc.abs() >= 1.0 {
            let up = self.wheel_acc > 0.0;
            self.queue.push(match (horizontal, up) {
                (false, true) => Action::Up,
                (false, false) => Action::Down,
                (true, true) => Action::Left,
                (true, false) => Action::Right,
            });
            self.wheel_acc -= self.wheel_acc.signum();
        }
    }

    pub fn pad_names(&self) -> Vec<String> {
        self.gilrs
            .as_ref()
            .map(|g| g.gamepads().map(|(_, p)| p.name().to_string()).collect())
            .unwrap_or_default()
    }

    /// The controller as a game sees it: keyboard and every gamepad combined.
    pub fn pad_state(&self) -> crate::runtime::PadState {
        use lumen::pad as b;
        let mut st = crate::runtime::PadState { buttons: self.keys & !RS_ALL, axes: [0; 6] };
        let k = self.keys;
        for (bit, axis, v) in [(RS_LEFT, 2, -127), (RS_RIGHT, 2, 127), (RS_UP, 3, -127), (RS_DOWN, 3, 127)] {
            if k & bit != 0 {
                st.axes[axis] += v;
            }
        }
        if k & b::LEFT != 0 {
            st.axes[0] -= 127;
        }
        if k & b::RIGHT != 0 {
            st.axes[0] += 127;
        }
        if k & b::UP != 0 {
            st.axes[1] -= 127;
        }
        if k & b::DOWN != 0 {
            st.axes[1] += 127;
        }
        if let Some(g) = &self.gilrs {
            use gilrs::{Axis, Button};
            for (_, pad) in g.gamepads() {
                let map = [
                    (Button::DPadUp, b::UP), (Button::DPadDown, b::DOWN), (Button::DPadLeft, b::LEFT), (Button::DPadRight, b::RIGHT),
                    (Button::South, if self.swap_buttons { b::II } else { b::I }),
                    (Button::East, if self.swap_buttons { b::I } else { b::II }),
                    (Button::West, b::III), (Button::North, b::IV),
                    (Button::LeftTrigger, b::L1), (Button::RightTrigger, b::R1),
                    (Button::LeftTrigger2, b::L2), (Button::RightTrigger2, b::R2),
                    (Button::Start, b::START), (Button::Select, b::SELECT),
                    (Button::LeftThumb, b::L3), (Button::RightThumb, b::R3),
                ];
                for (btn, bit) in map {
                    if pad.is_pressed(btn) {
                        st.buttons |= bit;
                    }
                }
                let dz = self.dead_zone;
                let stick = |v: f32| -> i32 {
                    if v.abs() < dz { 0 } else { ((v.abs() - dz) / (1.0 - dz) * 127.0 * v.signum()) as i32 }
                };
                let ax = [
                    stick(pad.value(Axis::LeftStickX)),
                    -stick(pad.value(Axis::LeftStickY)),
                    stick(pad.value(Axis::RightStickX)),
                    -stick(pad.value(Axis::RightStickY)),
                ];
                for i in 0..4 {
                    if ax[i].abs() > st.axes[i].abs() {
                        st.axes[i] = ax[i];
                    }
                }
                let trig = |b: Button| pad.button_data(b).map(|d| (d.value() * 255.0) as i32).unwrap_or(0);
                st.axes[4] = st.axes[4].max(trig(Button::LeftTrigger2));
                st.axes[5] = st.axes[5].max(trig(Button::RightTrigger2));
            }
        }
        if st.buttons & b::L2 != 0 {
            st.axes[4] = 255;
        }
        if st.buttons & b::R2 != 0 {
            st.axes[5] = 255;
        }
        st.axes = st.axes.map(|a| a.clamp(-255, 255));
        for i in 0..4 {
            st.axes[i] = st.axes[i].clamp(-127, 127);
        }
        st
    }

    pub fn take(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.queue)
    }
}

/// Keys standing in for the right stick (not real buttons: turned into
/// axes 2 and 3 by `pad_state`).
const RS_LEFT: u32 = 1 << 24;
const RS_RIGHT: u32 = 1 << 25;
const RS_UP: u32 = 1 << 26;
const RS_DOWN: u32 = 1 << 27;
const RS_ALL: u32 = RS_LEFT | RS_RIGHT | RS_UP | RS_DOWN;

/// Keyboard layout for games: arrows/WASD are the d-pad and left stick,
/// Space/Z = I, X = II, C = III, V = IV, Q/E = L1/R1, 1/3 = L2/R2,
/// Enter = Start, Tab = Select, IJKL = right stick, R/F = L3/R3.
fn key_button(code: KeyCode) -> Option<u32> {
    use lumen::pad as b;
    Some(match code {
        KeyCode::ArrowUp | KeyCode::KeyW => b::UP,
        KeyCode::ArrowDown | KeyCode::KeyS => b::DOWN,
        KeyCode::ArrowLeft | KeyCode::KeyA => b::LEFT,
        KeyCode::ArrowRight | KeyCode::KeyD => b::RIGHT,
        KeyCode::Space | KeyCode::KeyZ => b::I,
        KeyCode::KeyX => b::II,
        KeyCode::KeyC => b::III,
        KeyCode::KeyV => b::IV,
        KeyCode::KeyQ => b::L1,
        KeyCode::KeyE => b::R1,
        KeyCode::Digit1 => b::L2,
        KeyCode::Digit3 => b::R2,
        KeyCode::Enter | KeyCode::NumpadEnter => b::START,
        KeyCode::Tab => b::SELECT,
        KeyCode::KeyR => b::L3,
        KeyCode::KeyF => b::R3,
        KeyCode::KeyJ => RS_LEFT,
        KeyCode::KeyL => RS_RIGHT,
        KeyCode::KeyI => RS_UP,
        KeyCode::KeyK => RS_DOWN,
        _ => return None,
    })
}
