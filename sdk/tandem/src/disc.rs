//! Bay A and the Conduit.
//!
//! Reads are DMA transfers on one of four channels. They take real drive
//! time (seeks are ~110 ms), so start them early and keep playing while they
//! run. Destinations must be 32-byte aligned: the Conduit rounds them down.

use lumen::conduit as dma;

#[derive(Clone, Copy, Debug)]
pub struct File {
    pub id: i32,
    pub size: u32,
}

/// Looks up a file on the disc (paths like `tracks/ring.bin`).
pub fn open(path: &str) -> Option<File> {
    let id = unsafe { crate::sys::disc_open(path.as_ptr(), path.len()) };
    if id < 0 {
        return None;
    }
    let size = unsafe { crate::sys::disc_size(id) } as u32;
    Some(File { id, size })
}

/// A 32-byte aligned buffer for DMA.
pub struct DmaBuf {
    raw: Vec<u8>,
    off: usize,
    len: usize,
}

impl DmaBuf {
    pub fn new(len: usize) -> DmaBuf {
        let raw = vec![0u8; len + 32];
        let off = (32 - (raw.as_ptr() as usize % 32)) % 32;
        DmaBuf { raw, off, len }
    }
    pub fn as_ptr(&mut self) -> *mut u8 {
        self.raw[self.off..].as_mut_ptr()
    }
    pub fn bytes(&self) -> &[u8] {
        &self.raw[self.off..self.off + self.len]
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Idle,
    Busy,
    /// Bytes written.
    Done(u32),
    Error,
}

/// Starts a read into `dest`. `compressed` reads an LZ stream and unpacks it.
pub fn read(channel: u32, file: File, offset: u32, len: u32, dest: *mut u8, compressed: bool) -> bool {
    let flags = if compressed { dma::LZ } else { 0 };
    unsafe { crate::sys::conduit_read(channel, file.id, offset, dest, len, flags) == 0 }
}

pub fn status(channel: u32) -> Status {
    match unsafe { crate::sys::conduit_status(channel) } {
        dma::IDLE => Status::Idle,
        dma::BUSY => Status::Busy,
        dma::DONE => Status::Done(unsafe { crate::sys::conduit_result(channel) } as u32),
        _ => Status::Error,
    }
}

/// Reads a whole file, waiting frame by frame (call during loading screens).
/// `on_wait` runs once per frame while the drive works.
pub fn load(path: &str, mut on_wait: impl FnMut()) -> Option<Vec<u8>> {
    let f = open(path)?;
    let mut buf = DmaBuf::new(f.size as usize);
    if !read(3, f, 0, f.size, buf.as_ptr(), false) {
        return None;
    }
    loop {
        match status(3) {
            Status::Done(_) => return Some(buf.bytes().to_vec()),
            Status::Error | Status::Idle => return None,
            Status::Busy => {
                on_wait();
                crate::vsync();
            }
        }
    }
}

/// What is in Bay A right now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bay {
    Empty,
    Open,
    Reading,
    /// The game's own disc: reads work.
    Game,
    /// An audio CD: see [`cd`].
    Audio,
    Other,
}

pub fn bay() -> Bay {
    use lumen::bay as b;
    match unsafe { crate::sys::bay_state() } {
        b::OPEN => Bay::Open,
        b::READING => Bay::Reading,
        b::GAME => Bay::Game,
        b::AUDIO => Bay::Audio,
        b::OTHER => Bay::Other,
        _ => Bay::Empty,
    }
}

/// A counter that changes whenever Bay A does (a disc went in or out).
pub fn bay_changes() -> u32 {
    unsafe { crate::sys::bay_changes() as u32 }
}

/// CD audio from an audio CD in Bay A, mixed into the Chorus output. Reads
/// at 1x, so it never competes with the Conduit: the game's own disc isn't
/// in the drive while a music CD is.
pub mod cd {
    /// Tracks on the audio CD (0 when there isn't one).
    pub fn tracks() -> u32 {
        unsafe { crate::sys::cd_tracks().max(0) as u32 }
    }

    /// A track's length in seconds (tracks count from 0).
    pub fn length(track: u32) -> f32 {
        unsafe { crate::sys::cd_track_length(track) }
    }

    /// Plays from the start of a track; later tracks follow, and the disc
    /// loops. Returns false without an audio CD.
    pub fn play(track: u32) -> bool {
        unsafe { crate::sys::cd_play(track) == 0 }
    }

    pub fn stop() {
        unsafe { crate::sys::cd_stop() }
    }

    /// 0..1, ramped by the hardware to avoid clicks.
    pub fn volume(v: f32) {
        unsafe { crate::sys::cd_volume(v) }
    }

    /// The track playing and the time into it, if any.
    pub fn position() -> Option<(u32, f32)> {
        let t = unsafe { crate::sys::cd_track() };
        (t >= 0).then(|| (t as u32, unsafe { crate::sys::cd_time() }))
    }
}
