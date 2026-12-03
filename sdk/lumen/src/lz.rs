//! The Conduit's hardware decompressor format: LZ4 blocks.
//!
//! A compressed stream on disc is a 4-byte little-endian decompressed size
//! followed by one LZ4 block. The Conduit decompresses at about 40 MB/s as
//! data arrives from the drive.

use alloc::vec::Vec;

/// Compresses `data` (greedy, 64 KB window).
pub fn compress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 2 + 16);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    const HASH_BITS: u32 = 14;
    let mut table = alloc::vec![usize::MAX; 1 << HASH_BITS];
    let hash = |p: usize| -> usize {
        let v = u32::from_le_bytes([data[p], data[p + 1], data[p + 2], data[p + 3]]);
        (v.wrapping_mul(2654435761) >> (32 - HASH_BITS)) as usize
    };
    let n = data.len();
    let mut anchor = 0;
    let mut i = 0;
    // The last 5 bytes are always literals; matches must end 5 bytes early.
    let limit = n.saturating_sub(12);
    while i < limit {
        let h = hash(i);
        let cand = table[h];
        table[h] = i;
        if cand != usize::MAX && i - cand <= 0xFFFF && data[cand..cand + 4] == data[i..i + 4] {
            let mut len = 4;
            while i + len < n - 5 && data[cand + len] == data[i + len] {
                len += 1;
            }
            emit(&mut out, &data[anchor..i], Some(((i - cand) as u16, len)));
            i += len;
            anchor = i;
        } else {
            i += 1;
        }
    }
    emit(&mut out, &data[anchor..], None);
    out
}

fn put_len(out: &mut Vec<u8>, mut n: usize) {
    while n >= 255 {
        out.push(255);
        n -= 255;
    }
    out.push(n as u8);
}

fn emit(out: &mut Vec<u8>, lit: &[u8], m: Option<(u16, usize)>) {
    let ll = lit.len();
    let ml = m.map(|m| m.1 - 4).unwrap_or(0);
    let token = ((ll.min(15) as u8) << 4) | ml.min(15) as u8;
    out.push(token);
    if ll >= 15 {
        put_len(out, ll - 15);
    }
    out.extend_from_slice(lit);
    if let Some((off, _)) = m {
        out.extend_from_slice(&off.to_le_bytes());
        if ml >= 15 {
            put_len(out, ml - 15);
        }
    }
}

/// Size the stream decompresses to.
pub fn decompressed_size(src: &[u8]) -> Option<usize> {
    Some(u32::from_le_bytes(src.get(..4)?.try_into().ok()?) as usize)
}

/// Decompresses a stream. Returns None if it is corrupt.
pub fn decompress(src: &[u8]) -> Option<Vec<u8>> {
    let size = decompressed_size(src)?;
    let mut out: Vec<u8> = Vec::with_capacity(size);
    let mut i = 4;
    while i < src.len() {
        let token = src[i];
        i += 1;
        let mut ll = (token >> 4) as usize;
        if ll == 15 {
            loop {
                let b = *src.get(i)?;
                i += 1;
                ll += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        out.extend_from_slice(src.get(i..i + ll)?);
        i += ll;
        if i >= src.len() {
            break;
        }
        let off = u16::from_le_bytes([*src.get(i)?, *src.get(i + 1)?]) as usize;
        i += 2;
        let mut ml = (token & 15) as usize;
        if ml == 15 {
            loop {
                let b = *src.get(i)?;
                i += 1;
                ml += b as usize;
                if b != 255 {
                    break;
                }
            }
        }
        ml += 4;
        if off == 0 || off > out.len() {
            return None;
        }
        let start = out.len() - off;
        for k in 0..ml {
            let b = out[start + k];
            out.push(b);
        }
        if out.len() > size {
            return None;
        }
    }
    (out.len() == size).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut data = Vec::new();
        for i in 0..20000u32 {
            data.push((i % 251) as u8);
            if i % 7 == 0 {
                data.extend_from_slice(b"tandem tandem tandem");
            }
        }
        for d in [&data[..], &b""[..], &b"abc"[..], &[7u8; 1000][..]] {
            let c = compress(d);
            assert_eq!(decompress(&c).unwrap(), d);
        }
        assert!(compress(&data).len() < data.len() / 2);
    }
}
