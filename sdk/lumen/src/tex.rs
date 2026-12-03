//! Texture formats and the swizzled layout.
//!
//! Lumen samples textures only in its swizzled layout: texels are stored in
//! Morton (Z) order, so neighbours in 2D sit close together in RAM. A linear
//! image handed to the GPU comes out scrambled. Use [`swizzle`] (or the
//! mastering tool) to convert. Sizes are powers of two from 1 to 1024.
//!
//! Render targets (`cmd::TARGET`) are the exception: they are written and
//! sampled linearly, and must be at most 256×256.

use alloc::vec::Vec;

/// 32-bit 0xAARRGGBB (little-endian: B, G, R, A in memory).
pub const ARGB8888: u32 = 0;
/// 16-bit 5:6:5.
pub const RGB565: u32 = 1;
/// 16-bit 4:4:4:4 (A in the top nibble).
pub const ARGB4444: u32 = 2;
/// 8-bit index into a 256-entry ARGB8888 palette. Cheap and fast.
pub const PAL8: u32 = 3;
/// 8-bit luminance, alpha 1.
pub const L8: u32 = 4;
/// Linear ARGB8888, for render targets.
pub const LINEAR8888: u32 = 5;

pub const MAX_LOG2: u32 = 10;
pub const TARGET_MAX_LOG2: u32 = 8;

pub fn bytes_per_texel(format: u32) -> usize {
    match format {
        ARGB8888 | LINEAR8888 => 4,
        RGB565 | ARGB4444 => 2,
        _ => 1,
    }
}

/// Spreads the low 16 bits of `v` to the even bit positions.
#[inline]
pub fn spread(mut v: u32) -> u32 {
    v &= 0xFFFF;
    v = (v | (v << 8)) & 0x00FF_00FF;
    v = (v | (v << 4)) & 0x0F0F_0F0F;
    v = (v | (v << 2)) & 0x3333_3333;
    v = (v | (v << 1)) & 0x5555_5555;
    v
}

/// Index of texel (x, y) in the swizzled layout of a 2^lw × 2^lh texture.
/// Bits of x and y interleave (x first) while both have bits left; the
/// remaining high bits of the longer side follow.
#[inline]
pub fn texel_index(x: u32, y: u32, lw: u32, lh: u32) -> u32 {
    let m = lw.min(lh);
    let mask = (1 << m) - 1;
    let low = spread(x & mask) | (spread(y & mask) << 1);
    let high = if lw > lh { x >> m } else { y >> m };
    low | (high << (2 * m))
}

/// Converts a linear (row-major) image to the swizzled layout.
pub fn swizzle<T: Copy + Default>(linear: &[T], lw: u32, lh: u32) -> Vec<T> {
    let (w, h) = (1u32 << lw, 1u32 << lh);
    let mut out = alloc::vec![T::default(); (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            out[texel_index(x, y, lw, lh) as usize] = linear[(y * w + x) as usize];
        }
    }
    out
}

/// Converts a swizzled image back to row-major order.
pub fn unswizzle<T: Copy + Default>(sw: &[T], lw: u32, lh: u32) -> Vec<T> {
    let (w, h) = (1u32 << lw, 1u32 << lh);
    let mut out = alloc::vec![T::default(); (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            out[(y * w + x) as usize] = sw[texel_index(x, y, lw, lh) as usize];
        }
    }
    out
}

/// Packs 8-bit RGBA into the 16-bit formats.
pub fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    ((r as u16 >> 3) << 11) | ((g as u16 >> 2) << 5) | (b as u16 >> 3)
}

pub fn argb4444(r: u8, g: u8, b: u8, a: u8) -> u16 {
    ((a as u16 >> 4) << 12) | ((r as u16 >> 4) << 8) | ((g as u16 >> 4) << 4) | (b as u16 >> 4)
}

pub fn argb(r: u8, g: u8, b: u8, a: u8) -> u32 {
    (a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn morton() {
        assert_eq!(texel_index(1, 0, 2, 2), 1);
        assert_eq!(texel_index(0, 1, 2, 2), 2);
        assert_eq!(texel_index(3, 3, 2, 2), 15);
        // 8x2: low bits square 2x2 blocks, then x high bits
        assert_eq!(texel_index(2, 0, 3, 1), 4);
        let img: Vec<u32> = (0..32).collect();
        assert_eq!(unswizzle(&swizzle(&img, 3, 2), 3, 2), img);
    }
}
