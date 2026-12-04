//! The controller LCD: position, lap, speed and a live map of the loop
//! with every craft on it. Sent at the pad's 30 Hz.

use common::Path;
use tandem::lcd::{Lcd, LIGHT, MID, ON, W};

pub struct PadScreen {
    lcd: Lcd,
    /// The track outline, pre-scaled into the map box.
    outline: Vec<(i32, i32)>,
    /// World x/z to map pixels: (x0, z0, scale, ox, oy).
    xf: (f32, f32, f32, f32, f32),
    frame: u32,
}

/// What the screen shows this frame.
pub enum View<'a> {
    Title { record: Option<&'a str> },
    Countdown(u32),
    Race { pos: usize, lap: u32, laps: u32, kmh: f32, speed: f32, boost: bool, crafts: &'a [(f32, f32, bool)] },
    Paused,
    Finished { pos: usize, time: &'a str },
}

const MAP_X: i32 = 46;
const MAP_W: i32 = 49;
const MAP_H: i32 = 52;

impl PadScreen {
    pub fn new(path: &Path) -> PadScreen {
        let (mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for s in &path.samples {
            x0 = x0.min(s.pos[0]);
            x1 = x1.max(s.pos[0]);
            z0 = z0.min(s.pos[2]);
            z1 = z1.max(s.pos[2]);
        }
        let scale = ((MAP_W - 4) as f32 / (x1 - x0)).min((MAP_H - 4) as f32 / (z1 - z0));
        let ox = MAP_X as f32 + (MAP_W as f32 - (x1 - x0) * scale) / 2.0;
        let oy = 1.0 + (MAP_H as f32 - (z1 - z0) * scale) / 2.0;
        let xf = (x0, z0, scale, ox, oy);
        let outline = path.samples.iter().step_by(3).map(|s| map_pt(xf, s.pos[0], s.pos[2])).collect();
        PadScreen { lcd: Lcd::new(), outline, xf, frame: 0 }
    }

    /// Draws and sends a frame (every other video frame: the pad runs at 30 Hz).
    pub fn update(&mut self, view: View) {
        self.frame += 1;
        if self.frame % 2 != 0 {
            return;
        }
        let blink = self.frame % 20 < 12;
        let l = &mut self.lcd;
        l.clear(0);
        match view {
            View::Title { record } => {
                l.text_center("LUMEN", W / 2, 6, 3, ON);
                l.text_center("PRIX", W / 2, 30, 2, MID);
                l.rect(10, 27, 76, 1, LIGHT);
                match record {
                    Some(r) if !blink => {
                        l.text_center("RECORD", W / 2, 47, 1, MID);
                        l.text_center(r, W / 2, 56, 1, ON);
                    }
                    _ => {
                        if blink {
                            l.text_center("PRESS START", W / 2, 52, 1, ON);
                        }
                    }
                }
            }
            View::Countdown(n) => {
                if n > 0 {
                    l.text_center(&format!("{}", n), W / 2, 7, 7, ON);
                } else {
                    l.text_center("GO!", W / 2, 14, 5, ON);
                }
            }
            View::Race { pos, lap, laps, kmh, speed, boost, crafts } => {
                // position, big, with its suffix
                let s = format!("{}", pos);
                let w = l.text(&s, 2, 2, 4, ON);
                let suffix = match pos {
                    1 => "ST",
                    2 => "ND",
                    3 => "RD",
                    _ => "TH",
                };
                l.text(suffix, 4 + w, 2, 1, ON);
                l.text(&format!("/{}", crafts.len()), 4 + w, 13, 1, MID);
                l.text(&format!("LAP {}/{}", lap, laps), 2, 34, 1, ON);
                if boost {
                    l.text("BOOST", 2, 44, 1, if blink { ON } else { MID });
                } else {
                    l.text(&format!("{:>3}", kmh as u32), 2, 44, 1, MID);
                    l.text("KMH", 22, 44, 1, LIGHT);
                }
                // the map
                l.frame(MAP_X - 1, 0, MAP_W + 2, MAP_H + 2, LIGHT);
                for k in 0..self.outline.len() {
                    let a = self.outline[k];
                    let b = self.outline[(k + 1) % self.outline.len()];
                    line(l, a, b, MID);
                }
                for &(x, z, you) in crafts {
                    let (px, py) = map_pt(self.xf, x, z);
                    if you {
                        if blink {
                            l.rect(px - 1, py - 1, 3, 3, ON);
                        } else {
                            l.frame(px - 2, py - 2, 5, 5, ON);
                        }
                    } else {
                        l.rect(px, py, 2, 2, ON);
                    }
                }
                // speed along the bottom; inverted while boosting
                l.bar(0, 55, W, 9, speed, if boost && blink { MID } else { ON });
            }
            View::Paused => {
                l.text_center("PAUSED", W / 2, 22, 2, ON);
            }
            View::Finished { pos, time } => {
                l.text_center("FINISH", W / 2, 4, 2, ON);
                l.text_center(&format!("P{}", pos), W / 2, 24, 3, ON);
                l.text_center(time, W / 2, 52, 1, MID);
            }
        }
        l.present();
    }
}

fn map_pt(xf: (f32, f32, f32, f32, f32), x: f32, z: f32) -> (i32, i32) {
    let (x0, z0, s, ox, oy) = xf;
    ((ox + (x - x0) * s) as i32, (oy + (z - z0) * s) as i32)
}

fn line(l: &mut Lcd, a: (i32, i32), b: (i32, i32), shade: u8) {
    let (mut x, mut y) = a;
    let (dx, dy) = ((b.0 - x).abs(), -(b.1 - y).abs());
    let (sx, sy) = (if x < b.0 { 1 } else { -1 }, if y < b.1 { 1 } else { -1 });
    let mut err = dx + dy;
    loop {
        l.pixel(x, y, shade);
        if (x, y) == b {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}
