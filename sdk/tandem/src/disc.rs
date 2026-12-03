//! Bay A and the Conduit.
//!
//! Reads are DMA transfers on one of four channels. They take real drive
//! time (seeks are ~110 ms), so start them early and keep playing while they
//! run. Destinations must be 32-byte aligned: the Conduit rounds them down.

use lumen::conduit as cd;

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
    let flags = if compressed { cd::LZ } else { 0 };
    unsafe { crate::sys::conduit_read(channel, file.id, offset, dest, len, flags) == 0 }
}

pub fn status(channel: u32) -> Status {
    match unsafe { crate::sys::conduit_status(channel) } {
        cd::IDLE => Status::Idle,
        cd::BUSY => Status::Busy,
        cd::DONE => Status::Done(unsafe { crate::sys::conduit_result(channel) } as u32),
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
