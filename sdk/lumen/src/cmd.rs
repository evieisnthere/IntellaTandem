//! The Lumen command FIFO.
//!
//! Commands are little-endian 32-bit words written into a ring buffer in main
//! RAM. Each command starts with a header word: the opcode in the low 8 bits
//! and the number of payload words in bits 8..24. The GPU reads commands from
//! RAM when it reaches them, not when they are written.

use alloc::vec::Vec;

pub const NOP: u32 = 0x00;
/// flags (CLEAR_*), colour (0xAARRGGBB), depth (f32)
pub const CLEAR: u32 = 0x01;
/// x, y, w, h
pub const VIEWPORT: u32 = 0x02;
/// x, y, w, h
pub const SCISSOR: u32 = 0x03;
/// addr, words: vertex program bytecode in RAM
pub const VPROG: u32 = 0x04;
/// addr, words: pixel program bytecode in RAM
pub const PPROG: u32 = 0x05;
/// first, then 4 f32 per constant (count from the payload length)
pub const VCONST: u32 = 0x06;
/// first, then 4 f32 per constant
pub const PCONST: u32 = 0x07;
/// unit, addr, format, size (log2 w | log2 h << 8), flags (TEX_*), palette addr
pub const TEXTURE: u32 = 0x08;
/// key (STATE_*), value
pub const STATE: u32 = 0x09;
/// stride, then one word per attribute: slot | type << 8 | offset << 16
pub const VFORMAT: u32 = 0x0A;
/// prim, vertex addr, vertex count
pub const DRAW: u32 = 0x0B;
/// prim, vertex addr, index addr (u16), index count
pub const DRAW_INDEXED: u32 = 0x0C;
/// Show the finished frame at the next vertical blank.
pub const FLIP: u32 = 0x0D;
/// ring offset: continue reading at this offset (used to wrap the ring)
pub const JUMP: u32 = 0x0E;
/// value: when the GPU reaches it, `gpu_fence()` returns this value
pub const FENCE: u32 = 0x0F;
/// colour target addr (0 = back buffer), log2 w | log2 h << 8: render to a
/// small linear RGBA8888 texture in RAM, or back to the display.
pub const TARGET: u32 = 0x10;

pub const CLEAR_COLOR: u32 = 1;
pub const CLEAR_DEPTH: u32 = 2;

pub const PRIM_TRIANGLES: u32 = 0;
pub const PRIM_STRIP: u32 = 1;

/// Blend: BLEND_OPAQUE, BLEND_ALPHA, BLEND_ADD, BLEND_MULTIPLY.
pub const STATE_BLEND: u32 = 0;
/// 0 = off, 1 = less, 2 = less or equal, 3 = always (write only)
pub const STATE_DEPTH_TEST: u32 = 1;
pub const STATE_DEPTH_WRITE: u32 = 2;
/// 0 = none, 1 = clockwise faces culled, 2 = counter-clockwise culled
pub const STATE_CULL: u32 = 3;
/// alpha test reference 0..255; pixels with alpha below it are discarded (0 = off)
pub const STATE_ALPHA_REF: u32 = 4;
/// 0/1: write colour
pub const STATE_COLOR_WRITE: u32 = 5;

pub const BLEND_OPAQUE: u32 = 0;
pub const BLEND_ALPHA: u32 = 1;
pub const BLEND_ADD: u32 = 2;
pub const BLEND_MULTIPLY: u32 = 3;

pub const DEPTH_OFF: u32 = 0;
pub const DEPTH_LESS: u32 = 1;
pub const DEPTH_LEQUAL: u32 = 2;
pub const DEPTH_ALWAYS: u32 = 3;

pub const CULL_NONE: u32 = 0;
pub const CULL_CW: u32 = 1;
pub const CULL_CCW: u32 = 2;

/// Texture flags.
pub const TEX_BILINEAR: u32 = 1;
pub const TEX_CLAMP_U: u32 = 2;
pub const TEX_CLAMP_V: u32 = 4;

/// Vertex attribute types.
pub const ATTR_F32X1: u32 = 0;
pub const ATTR_F32X2: u32 = 1;
pub const ATTR_F32X3: u32 = 2;
pub const ATTR_F32X4: u32 = 3;
/// four bytes, 0..255 → 0..1
pub const ATTR_U8X4N: u32 = 4;
/// two i16, → -1..1
pub const ATTR_S16X2N: u32 = 5;
/// four i16, → -1..1
pub const ATTR_S16X4N: u32 = 6;

pub fn attr_size(ty: u32) -> u32 {
    match ty {
        ATTR_F32X1 => 4,
        ATTR_F32X2 => 8,
        ATTR_F32X3 => 12,
        ATTR_F32X4 => 16,
        ATTR_U8X4N => 4,
        ATTR_S16X2N => 4,
        ATTR_S16X4N => 8,
        _ => 0,
    }
}

pub fn header(op: u32, len: usize) -> u32 {
    op | ((len as u32 & 0xFFFF) << 8)
}

/// Builds a list of command words. Games copy the words into the ring.
#[derive(Default, Clone)]
pub struct Builder {
    pub words: Vec<u32>,
}

impl Builder {
    pub fn new() -> Builder {
        Builder { words: Vec::new() }
    }

    pub fn clear(&mut self) {
        self.words.clear();
    }

    pub fn raw(&mut self, op: u32, payload: &[u32]) -> &mut Self {
        self.words.push(header(op, payload.len()));
        self.words.extend_from_slice(payload);
        self
    }

    pub fn clear_target(&mut self, flags: u32, argb: u32, depth: f32) -> &mut Self {
        self.raw(CLEAR, &[flags, argb, depth.to_bits()])
    }

    pub fn viewport(&mut self, x: u32, y: u32, w: u32, h: u32) -> &mut Self {
        self.raw(VIEWPORT, &[x, y, w, h])
    }

    pub fn scissor(&mut self, x: u32, y: u32, w: u32, h: u32) -> &mut Self {
        self.raw(SCISSOR, &[x, y, w, h])
    }

    pub fn vprog(&mut self, addr: u32, words: u32) -> &mut Self {
        self.raw(VPROG, &[addr, words])
    }

    pub fn pprog(&mut self, addr: u32, words: u32) -> &mut Self {
        self.raw(PPROG, &[addr, words])
    }

    fn consts(&mut self, op: u32, first: u32, values: &[[f32; 4]]) -> &mut Self {
        self.words.push(header(op, 1 + values.len() * 4));
        self.words.push(first);
        for v in values {
            self.words.extend(v.iter().map(|f| f.to_bits()));
        }
        self
    }

    pub fn vconst(&mut self, first: u32, values: &[[f32; 4]]) -> &mut Self {
        self.consts(VCONST, first, values)
    }

    pub fn pconst(&mut self, first: u32, values: &[[f32; 4]]) -> &mut Self {
        self.consts(PCONST, first, values)
    }

    pub fn texture(&mut self, unit: u32, addr: u32, format: u32, log2w: u32, log2h: u32, flags: u32, palette: u32) -> &mut Self {
        self.raw(TEXTURE, &[unit, addr, format, log2w | (log2h << 8), flags, palette])
    }

    pub fn state(&mut self, key: u32, value: u32) -> &mut Self {
        self.raw(STATE, &[key, value])
    }

    /// `attrs`: (slot, type, offset)
    pub fn vformat(&mut self, stride: u32, attrs: &[(u32, u32, u32)]) -> &mut Self {
        self.words.push(header(VFORMAT, 1 + attrs.len()));
        self.words.push(stride);
        for &(slot, ty, off) in attrs {
            self.words.push(slot | (ty << 8) | (off << 16));
        }
        self
    }

    pub fn draw(&mut self, prim: u32, vertices: u32, count: u32) -> &mut Self {
        self.raw(DRAW, &[prim, vertices, count])
    }

    pub fn draw_indexed(&mut self, prim: u32, vertices: u32, indices: u32, count: u32) -> &mut Self {
        self.raw(DRAW_INDEXED, &[prim, vertices, indices, count])
    }

    pub fn target(&mut self, addr: u32, log2w: u32, log2h: u32) -> &mut Self {
        self.raw(TARGET, &[addr, log2w | (log2h << 8)])
    }

    pub fn fence(&mut self, value: u32) -> &mut Self {
        self.raw(FENCE, &[value])
    }

    pub fn flip(&mut self) -> &mut Self {
        self.raw(FLIP, &[])
    }
}
