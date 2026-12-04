//! Streams track sections from the disc through the Conduit as the race
//! moves round the loop. Sections are LZ-compressed on disc and unpacked by
//! the Conduit's hardware on the way into RAM. A fixed pool of slots holds
//! the sections around the leader; the furthest behind are recycled.

use common::SectionView;
use tandem::disc::{self, DmaBuf, Status};

/// Largest unpacked section.
pub const SLOT_BYTES: usize = 128 * 1024;
pub const SLOTS: usize = 14;
/// Sections kept behind and ahead of the camera.
pub const BEHIND: isize = 2;
pub const AHEAD: isize = 9;
const CHANNELS: [u32; 2] = [0, 1];

#[derive(Clone, Copy, PartialEq)]
pub enum SlotState {
    Empty,
    Loading(u32),
    Ready(SectionView),
}

pub struct Slot {
    pub section: Option<usize>,
    pub state: SlotState,
    pub buf: DmaBuf,
    /// The GPU may still be reading this slot until it passes this fence.
    pub fence: u32,
}

pub struct Streamer {
    pub slots: Vec<Slot>,
    files: Vec<disc::File>,
    busy: [bool; 2],
    /// Sections read so far, and bytes.
    pub loads: u32,
    pub bytes: u64,
}

impl Streamer {
    pub fn new(count: usize) -> Streamer {
        let files = (0..count).filter_map(|i| disc::open(&format!("TRACK/S{:03}.LZ", i))).collect();
        let slots = (0..SLOTS).map(|_| Slot { section: None, state: SlotState::Empty, buf: DmaBuf::new(SLOT_BYTES), fence: 0 }).collect();
        Streamer { slots, files, busy: [false; 2], loads: 0, bytes: 0 }
    }

    pub fn count(&self) -> usize {
        self.files.len()
    }

    fn wanted(&self, around: usize) -> Vec<usize> {
        let n = self.files.len() as isize;
        // nearest first: the current section, then ahead, then behind
        let mut order = vec![0isize];
        for k in 1..=AHEAD {
            order.push(k);
            if k <= BEHIND {
                order.push(-k);
            }
        }
        order.iter().map(|k| (around as isize + k).rem_euclid(n) as usize).collect()
    }

    /// Polls transfers and starts new ones. `reached` says which fences the
    /// GPU has passed.
    pub fn update(&mut self, around: usize, reached: impl Fn(u32) -> bool) {
        // finished transfers
        for s in &mut self.slots {
            if let SlotState::Loading(ch) = s.state {
                match disc::status(ch) {
                    Status::Done(n) => {
                        self.busy[ch as usize] = false;
                        self.loads += 1;
                        self.bytes += n as u64;
                        s.state = match SectionView::parse(&s.buf.bytes()[..n as usize]) {
                            Some(v) => SlotState::Ready(v),
                            None => SlotState::Empty,
                        };
                        if s.state == SlotState::Empty {
                            s.section = None;
                        }
                    }
                    Status::Error | Status::Idle => {
                        self.busy[ch as usize] = false;
                        s.state = SlotState::Empty;
                        s.section = None;
                    }
                    Status::Busy => {}
                }
            }
        }
        let want = self.wanted(around);
        for &sec in &want {
            if self.slots.iter().any(|s| s.section == Some(sec)) {
                continue;
            }
            let Some(chi) = self.busy.iter().position(|b| !b) else { break };
            // a free slot: empty, or holding a section no longer wanted and
            // no longer being drawn
            let free = self.slots.iter().position(|s| s.section.is_none()).or_else(|| {
                self.slots.iter().position(|s| {
                    matches!(s.state, SlotState::Ready(_)) && !want.contains(&s.section.unwrap_or(usize::MAX)) && reached(s.fence)
                })
            });
            let Some(si) = free else { break };
            let f = self.files[sec];
            let s = &mut self.slots[si];
            let ch = CHANNELS[chi];
            if disc::read(ch, f, 0, f.size, s.buf.as_ptr(), true) {
                s.section = Some(sec);
                s.state = SlotState::Loading(ch);
                self.busy[chi] = true;
            }
        }
    }

    /// How many of the sections around `around` are ready.
    #[allow(dead_code)]
    pub fn ready_around(&self, around: usize) -> usize {
        self.wanted(around)
            .iter()
            .filter(|&&sec| self.slots.iter().any(|s| s.section == Some(sec) && matches!(s.state, SlotState::Ready(_))))
            .count()
    }
}
