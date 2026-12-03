//! Lumen from a game: the command ring, programs and textures.
//!
//! Everything the GPU reads (commands, programs, textures, vertices) lives in
//! your RAM and is read when the GPU gets to it. Don't change or free data a
//! queued command still points at: wait for a [`Fifo::fence`] first.

use lumen::cmd::{self, Builder};
use lumen::shader;
use lumen::tex;

/// The command ring. [`Fifo::submit`] copies built commands into the ring,
/// waiting for the GPU when it is full, and wraps with a JUMP at the end.
pub struct Fifo {
    ring: Vec<u32>,
    /// write position, in words
    pos: usize,
    fence: u32,
    /// Commands for the current frame.
    pub cmds: Builder,
}

impl Fifo {
    /// `bytes` is at most 512 KB.
    pub fn new(bytes: usize) -> Fifo {
        let words = (bytes.min(lumen::hw::FIFO_MAX as usize) / 4).max(64);
        let ring = vec![0u32; words];
        let ok = unsafe { crate::sys::gpu_init(ring.as_ptr(), (words * 4) as u32) };
        assert!(ok != 0, "gpu_init failed");
        Fifo { ring, pos: 0, fence: 0, cmds: Builder::new() }
    }

    fn get(&self) -> usize {
        unsafe { crate::sys::gpu_get() as usize / 4 }
    }

    fn kick(&self) {
        unsafe { crate::sys::gpu_put((self.pos * 4) as u32) }
    }

    /// Copies `words` into the ring and lets the GPU see them.
    pub fn write(&mut self, words: &[u32]) {
        let size = self.ring.len();
        let mut rest = words;
        while !rest.is_empty() {
            // the most we write at once: a chunk that fits in half the ring,
            // ending on a command boundary
            let n = chunk(rest, size / 2);
            let w = &rest[..n];
            loop {
                let g = self.get();
                if g > self.pos {
                    if g - self.pos > n + 2 {
                        break;
                    }
                } else if size - self.pos > n + 2 {
                    break;
                } else if g > n + 2 {
                    // wrap: JUMP back to the start
                    self.ring[self.pos] = cmd::header(cmd::JUMP, 1);
                    self.ring[self.pos + 1] = 0;
                    self.pos = 0;
                    self.kick();
                    break;
                }
                // full: let the GPU catch up
                self.kick();
            }
            self.ring[self.pos..self.pos + n].copy_from_slice(w);
            self.pos += n;
            self.kick();
            rest = &rest[n..];
        }
    }

    /// Sends the commands built in [`Fifo::cmds`].
    pub fn submit(&mut self) {
        let words = core::mem::take(&mut self.cmds.words);
        self.write(&words);
        self.cmds.words = words;
        self.cmds.clear();
    }

    /// Queues a fence and returns its value; [`Fifo::reached`] says when the
    /// GPU has passed it.
    pub fn fence(&mut self) -> u32 {
        self.fence = self.fence.wrapping_add(1);
        let f = self.fence;
        self.cmds.fence(f);
        f
    }

    pub fn reached(&self, fence: u32) -> bool {
        let done = unsafe { crate::sys::gpu_fence() };
        done.wrapping_sub(fence) as i32 >= 0
    }

    /// Waits for the GPU to pass a fence.
    pub fn wait(&self, fence: u32) {
        while !self.reached(fence) {}
    }
}

/// How many words from the front of `w` make whole commands, up to `max`.
fn chunk(w: &[u32], max: usize) -> usize {
    let mut i = 0;
    while i < w.len() {
        let len = 1 + ((w[i] >> 8) & 0xFFFF) as usize;
        if i + len > max && i > 0 {
            break;
        }
        i += len;
    }
    i.min(w.len())
}

/// A vertex or pixel program in RAM.
pub struct Program {
    pub words: Vec<u32>,
}

impl Program {
    /// Assembles shader source (see the developer guide). Panics with the
    /// assembler's message on an error; assemble offline with
    /// `tandem-sdk asm` to catch these at build time.
    pub fn assemble(src: &str) -> Program {
        match shader::assemble(src) {
            Ok(p) => Program { words: p.encode() },
            Err(e) => panic!("shader: {}", e),
        }
    }

    /// Bytecode built offline.
    pub fn from_words(words: Vec<u32>) -> Program {
        Program { words }
    }

    pub fn addr(&self) -> u32 {
        self.words.as_ptr() as u32
    }

    pub fn len(&self) -> u32 {
        self.words.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

/// A texture in RAM, in the GPU's swizzled layout.
pub struct Texture {
    pub data: Vec<u8>,
    pub format: u32,
    pub lw: u32,
    pub lh: u32,
    pub palette: Vec<u32>,
}

impl Texture {
    /// From row-major ARGB8888 texels.
    pub fn argb(lw: u32, lh: u32, texels: &[u32]) -> Texture {
        let sw = tex::swizzle(texels, lw, lh);
        Texture { data: sw.iter().flat_map(|t| t.to_le_bytes()).collect(), format: tex::ARGB8888, lw, lh, palette: Vec::new() }
    }

    /// From row-major RGB565 texels.
    pub fn rgb565(lw: u32, lh: u32, texels: &[u16]) -> Texture {
        let sw = tex::swizzle(texels, lw, lh);
        Texture { data: sw.iter().flat_map(|t| t.to_le_bytes()).collect(), format: tex::RGB565, lw, lh, palette: Vec::new() }
    }

    /// From row-major 8-bit indices and a 256-colour ARGB palette.
    pub fn pal8(lw: u32, lh: u32, indices: &[u8], palette: &[u32]) -> Texture {
        let mut pal = palette.to_vec();
        pal.resize(256, 0);
        Texture { data: tex::swizzle(indices, lw, lh), format: tex::PAL8, lw, lh, palette: pal }
    }

    /// Already swizzled data, e.g. from the mastering tool.
    pub fn raw(format: u32, lw: u32, lh: u32, data: Vec<u8>, palette: Vec<u32>) -> Texture {
        Texture { data, format, lw, lh, palette }
    }

    pub fn bind(&self, b: &mut Builder, unit: u32, flags: u32) {
        b.texture(unit, self.data.as_ptr() as u32, self.format, self.lw, self.lh, flags, self.palette.as_ptr() as u32);
    }
}

/// Packs a colour for `CLEAR`.
pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    tex::argb(r, g, b, 255)
}
