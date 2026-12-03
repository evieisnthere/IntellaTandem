//! Input: the host keyboard and any gamepad, mapped onto the Tandem pad.
//!
//! Tandem pad -> host:
//!   D-pad / left stick  -> arrows, WASD, gamepad d-pad or left stick
//!   I   (confirm)       -> Enter / Space, gamepad south button
//!   II  (back)          -> Backspace / Escape, gamepad east button
//!   Start               -> Tab, gamepad start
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
    HostMenu,
    /// Left click at a framebuffer position.
    Click(i16, i16),
}

pub struct Input {
    pub queue: Vec<Action>,
    gilrs: Option<gilrs::Gilrs>,
    stick_dir: Option<Action>,
    stick_next: Option<Instant>,
    select_held: bool,
    wheel_acc: f32,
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
        Input { queue: Vec::new(), gilrs, stick_dir: None, stick_next: None, select_held: false, wheel_acc: 0.0 }
    }

    pub fn key(&mut self, event: &KeyEvent) {
        if event.state != ElementState::Pressed {
            return;
        }
        let PhysicalKey::Code(code) = event.physical_key else { return };
        let action = match code {
            KeyCode::ArrowUp | KeyCode::KeyW => Action::Up,
            KeyCode::ArrowDown | KeyCode::KeyS => Action::Down,
            KeyCode::ArrowLeft | KeyCode::KeyA => Action::Left,
            KeyCode::ArrowRight | KeyCode::KeyD => Action::Right,
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space => Action::Confirm,
            KeyCode::Backspace | KeyCode::Escape => Action::Back,
            KeyCode::Tab => Action::Start,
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
                    let a = match b {
                        Button::DPadUp => Some(Action::Up),
                        Button::DPadDown => Some(Action::Down),
                        Button::DPadLeft => Some(Action::Left),
                        Button::DPadRight => Some(Action::Right),
                        Button::South => Some(Action::Confirm),
                        Button::East => Some(Action::Back),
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
            if x.abs() > 0.6 || y.abs() > 0.6 {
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

    pub fn take(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.queue)
    }
}
