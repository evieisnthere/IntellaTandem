//! Lumen shader programs.
//!
//! A program is a header word (`VS_MAGIC` or `PS_MAGIC`), an instruction
//! count, then four words per instruction: the destination word and three
//! source words. [`assemble`] turns shader assembly into this bytecode.
//!
//! Vertex programs: inputs `v0`-`v7`, constants `c0`-`c95`, temporaries
//! `r0`-`r11`, outputs `oPos`, `oT0`-`oT3`, `oD0`-`oD1`. Up to 128
//! instructions.
//!
//! Pixel programs: inputs `t0`-`t3` (texture coordinates) and `v0`-`v1`
//! (colours), constants `c0`-`c7`, temporaries `r0`-`r5`, samplers `s0`-`s3`.
//! Up to 8 texture and 16 arithmetic instructions. The result is `r0`.
//! Pixel arithmetic is 12-bit fixed point: steps of 1/256, clamped to [-8, 8].

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

pub const VS_MAGIC: u32 = u32::from_le_bytes(*b"LVS1");
pub const PS_MAGIC: u32 = u32::from_le_bytes(*b"LPS1");

pub const VS_MAX_INSTR: usize = 128;
pub const PS_MAX_TEX: usize = 8;
pub const PS_MAX_ARITH: usize = 16;
pub const VS_CONSTS: usize = 96;
pub const PS_CONSTS: usize = 8;
pub const VS_TEMPS: usize = 12;
pub const PS_TEMPS: usize = 6;

/// Register files.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum File {
    Temp = 0,
    /// v: vertex inputs, or pixel colours
    Input = 1,
    Const = 2,
    /// oT (vertex output) / t (pixel input)
    Tex = 3,
    /// oD (vertex output)
    Color = 4,
    /// oPos
    Pos = 5,
    Sampler = 6,
}

impl File {
    fn from(n: u32) -> Option<File> {
        Some(match n {
            0 => File::Temp,
            1 => File::Input,
            2 => File::Const,
            3 => File::Tex,
            4 => File::Color,
            5 => File::Pos,
            6 => File::Sampler,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Op {
    Mov = 1,
    Add,
    Sub,
    Mul,
    Mad,
    Dp3,
    Dp4,
    Rcp,
    Rsq,
    Min,
    Max,
    Slt,
    Sge,
    Frc,
    Exp,
    Log,
    Lrp,
    Cmp,
    Texld,
    Abs,
}

const OPS: &[(&str, Op, usize)] = &[
    ("mov", Op::Mov, 1),
    ("add", Op::Add, 2),
    ("sub", Op::Sub, 2),
    ("mul", Op::Mul, 2),
    ("mad", Op::Mad, 3),
    ("dp3", Op::Dp3, 2),
    ("dp4", Op::Dp4, 2),
    ("rcp", Op::Rcp, 1),
    ("rsq", Op::Rsq, 1),
    ("min", Op::Min, 2),
    ("max", Op::Max, 2),
    ("slt", Op::Slt, 2),
    ("sge", Op::Sge, 2),
    ("frc", Op::Frc, 1),
    ("exp", Op::Exp, 1),
    ("log", Op::Log, 1),
    ("lrp", Op::Lrp, 3),
    ("cmp", Op::Cmp, 3),
    ("texld", Op::Texld, 2),
    ("abs", Op::Abs, 1),
];

impl Op {
    fn from(n: u32) -> Option<Op> {
        OPS.iter().find(|o| o.1 as u32 == n).map(|o| o.1)
    }
    pub fn sources(self) -> usize {
        // a match, not a table search: the GPU asks this per instruction
        match self {
            Op::Mov | Op::Rcp | Op::Rsq | Op::Frc | Op::Exp | Op::Log | Op::Abs => 1,
            Op::Mad | Op::Lrp | Op::Cmp => 3,
            _ => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Src {
    pub file: File,
    pub index: u8,
    /// Two bits per component: x = 0, y = 1, z = 2, w = 3.
    pub swizzle: [u8; 4],
    pub negate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Instr {
    pub op: Op,
    pub saturate: bool,
    /// Bit 0 = x ... bit 3 = w.
    pub mask: u8,
    pub dst_file: File,
    pub dst_index: u8,
    pub src: [Src; 3],
}

const NO_SRC: Src = Src { file: File::Temp, index: 0, swizzle: [0, 1, 2, 3], negate: false };

impl Instr {
    pub fn encode(&self, out: &mut Vec<u32>) {
        out.push(self.op as u32 | (self.saturate as u32) << 8 | (self.mask as u32) << 12
                 | (self.dst_file as u32) << 16 | (self.dst_index as u32) << 20);
        for s in &self.src {
            let sw = s.swizzle[0] as u32 | (s.swizzle[1] as u32) << 2 | (s.swizzle[2] as u32) << 4 | (s.swizzle[3] as u32) << 6;
            out.push(s.file as u32 | (s.index as u32) << 4 | sw << 12 | (s.negate as u32) << 20);
        }
    }

    pub fn decode(w: &[u32]) -> Option<Instr> {
        let d = w[0];
        let src = |x: u32| -> Option<Src> {
            let sw = (x >> 12) & 0xFF;
            Some(Src {
                file: File::from(x & 0xF)?,
                index: ((x >> 4) & 0xFF) as u8,
                swizzle: [(sw & 3) as u8, ((sw >> 2) & 3) as u8, ((sw >> 4) & 3) as u8, ((sw >> 6) & 3) as u8],
                negate: (x >> 20) & 1 == 1,
            })
        };
        Some(Instr {
            op: Op::from(d & 0xFF)?,
            saturate: (d >> 8) & 1 == 1,
            mask: ((d >> 12) & 0xF) as u8,
            dst_file: File::from((d >> 16) & 0xF)?,
            dst_index: ((d >> 20) & 0xFF) as u8,
            src: [src(w[1])?, src(w[2])?, src(w[3])?],
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Vertex,
    Pixel,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub stage: Stage,
    pub code: Vec<Instr>,
}

impl Program {
    pub fn texture_ops(&self) -> usize {
        self.code.iter().filter(|i| i.op == Op::Texld).count()
    }

    pub fn arith_ops(&self) -> usize {
        self.code.len() - self.texture_ops()
    }

    pub fn encode(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(2 + self.code.len() * 4);
        out.push(if self.stage == Stage::Vertex { VS_MAGIC } else { PS_MAGIC });
        out.push(self.code.len() as u32);
        for i in &self.code {
            i.encode(&mut out);
        }
        out
    }

    /// Decodes and validates bytecode the way the GPU does.
    pub fn decode(words: &[u32]) -> Result<Program, String> {
        if words.len() < 2 {
            return Err("program too short".into());
        }
        let stage = match words[0] {
            VS_MAGIC => Stage::Vertex,
            PS_MAGIC => Stage::Pixel,
            _ => return Err("not a Lumen program".into()),
        };
        let n = words[1] as usize;
        if words.len() < 2 + n * 4 {
            return Err("program truncated".into());
        }
        let mut code = Vec::with_capacity(n);
        for k in 0..n {
            let w = &words[2 + k * 4..6 + k * 4];
            code.push(Instr::decode(w).ok_or_else(|| format!("bad instruction {}", k))?);
        }
        let p = Program { stage, code };
        p.validate()?;
        Ok(p)
    }

    pub fn validate(&self) -> Result<(), String> {
        match self.stage {
            Stage::Vertex => {
                if self.code.len() > VS_MAX_INSTR {
                    return Err(format!("{} instructions (vertex programs allow {})", self.code.len(), VS_MAX_INSTR));
                }
            }
            Stage::Pixel => {
                if self.texture_ops() > PS_MAX_TEX {
                    return Err(format!("{} texture instructions (pixel programs allow {})", self.texture_ops(), PS_MAX_TEX));
                }
                if self.arith_ops() > PS_MAX_ARITH {
                    return Err(format!("{} arithmetic instructions (pixel programs allow {})", self.arith_ops(), PS_MAX_ARITH));
                }
            }
        }
        for (k, i) in self.code.iter().enumerate() {
            let line = k + 1;
            let ok_dst = match (self.stage, i.dst_file) {
                (Stage::Vertex, File::Temp) => (i.dst_index as usize) < VS_TEMPS,
                (Stage::Vertex, File::Pos) => true,
                (Stage::Vertex, File::Tex) => i.dst_index < 4,
                (Stage::Vertex, File::Color) => i.dst_index < 2,
                (Stage::Pixel, File::Temp) => (i.dst_index as usize) < PS_TEMPS,
                _ => false,
            };
            if !ok_dst {
                return Err(format!("instruction {}: can't write that register", line));
            }
            if i.op == Op::Texld {
                if self.stage != Stage::Pixel {
                    return Err(format!("instruction {}: texld is pixel-only", line));
                }
                if i.src[0].file != File::Tex || i.src[0].index > 3 || i.src[1].file != File::Sampler || i.src[1].index > 3 {
                    return Err(format!("instruction {}: texld needs tN, sN", line));
                }
                continue;
            }
            if (i.op == Op::Lrp || i.op == Op::Cmp) && self.stage != Stage::Pixel {
                return Err(format!("instruction {}: lrp and cmp are pixel-only", line));
            }
            for s in &i.src[..i.op.sources()] {
                let ok = match (self.stage, s.file) {
                    (Stage::Vertex, File::Temp) => (s.index as usize) < VS_TEMPS,
                    (Stage::Vertex, File::Input) => s.index < 8,
                    (Stage::Vertex, File::Const) => (s.index as usize) < VS_CONSTS,
                    (Stage::Pixel, File::Temp) => (s.index as usize) < PS_TEMPS,
                    (Stage::Pixel, File::Input) => s.index < 2,
                    (Stage::Pixel, File::Tex) => s.index < 4,
                    (Stage::Pixel, File::Const) => (s.index as usize) < PS_CONSTS,
                    _ => false,
                };
                if !ok {
                    return Err(format!("instruction {}: can't read that register", line));
                }
            }
        }
        Ok(())
    }
}

/// Assembles shader source. The first statement is `vs.1` or `ps.1`.
/// `m4x4 dst, src, cN` expands to four `dp4`s. Comments start with `;` or `//`.
pub fn assemble(src: &str) -> Result<Program, String> {
    let mut stage = None;
    let mut code = Vec::new();
    for (ln, raw) in src.lines().enumerate() {
        let line_no = ln + 1;
        let line = raw.split(';').next().unwrap_or("");
        let line = line.split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let err = |m: &str| format!("line {}: {}", line_no, m);
        if stage.is_none() {
            stage = Some(match line {
                "vs.1" => Stage::Vertex,
                "ps.1" => Stage::Pixel,
                _ => return Err(err("expected vs.1 or ps.1")),
            });
            continue;
        }
        let st = stage.unwrap();
        let (mnemonic, rest) = match line.find(char::is_whitespace) {
            Some(i) => (&line[..i], line[i..].trim()),
            None => (line, ""),
        };
        let (name, saturate) = match mnemonic.strip_suffix("_sat") {
            Some(n) => (n, true),
            None => (mnemonic, false),
        };
        let args: Vec<&str> = rest.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
        if name == "m4x4" || name == "m3x4" {
            if args.len() != 3 {
                return Err(err("m4x4 needs dst, src, cN"));
            }
            let (df, di, _) = parse_dst(args[0], st).map_err(|m| err(&m))?;
            let s = parse_src(args[1], st).map_err(|m| err(&m))?;
            let c = parse_src(args[2], st).map_err(|m| err(&m))?;
            let rows = if name == "m4x4" { 4 } else { 3 };
            for r in 0..rows {
                let mut cr = c;
                cr.index += r as u8;
                code.push(Instr { op: Op::Dp4, saturate, mask: 1 << r, dst_file: df, dst_index: di, src: [s, cr, NO_SRC] });
            }
            continue;
        }
        let op = OPS.iter().find(|o| o.0 == name).ok_or_else(|| err(&format!("unknown instruction '{}'", name)))?;
        if args.len() != op.2 + 1 {
            return Err(err(&format!("{} takes {} operands", name, op.2 + 1)));
        }
        let (df, di, mask) = parse_dst(args[0], st).map_err(|m| err(&m))?;
        let mut srcs = [NO_SRC; 3];
        for k in 0..op.2 {
            srcs[k] = parse_src(args[k + 1], st).map_err(|m| err(&m))?;
        }
        code.push(Instr { op: op.1, saturate, mask, dst_file: df, dst_index: di, src: srcs });
    }
    let p = Program { stage: stage.ok_or("empty program")?, code };
    p.validate()?;
    Ok(p)
}

fn parse_reg(s: &str, st: Stage) -> Result<(File, u8), String> {
    let lower = s;
    let (file, num) = if let Some(n) = lower.strip_prefix("oPos") {
        if !n.is_empty() {
            return Err(format!("bad register '{}'", s));
        }
        return Ok((File::Pos, 0));
    } else if let Some(n) = lower.strip_prefix("oT") {
        (File::Tex, n)
    } else if let Some(n) = lower.strip_prefix("oD") {
        (File::Color, n)
    } else if let Some(n) = lower.strip_prefix('r') {
        (File::Temp, n)
    } else if let Some(n) = lower.strip_prefix('v') {
        (File::Input, n)
    } else if let Some(n) = lower.strip_prefix('c') {
        (File::Const, n)
    } else if let Some(n) = lower.strip_prefix('t') {
        if st == Stage::Vertex {
            return Err(format!("'{}': vertex programs write oT, not t", s));
        }
        (File::Tex, n)
    } else if let Some(n) = lower.strip_prefix('s') {
        (File::Sampler, n)
    } else {
        return Err(format!("bad register '{}'", s));
    };
    let idx: u8 = num.parse().map_err(|_| format!("bad register '{}'", s))?;
    Ok((file, idx))
}

fn comp(c: char) -> Option<u8> {
    Some(match c {
        'x' | 'r' => 0,
        'y' | 'g' => 1,
        'z' | 'b' => 2,
        'w' | 'a' => 3,
        _ => return None,
    })
}

fn parse_dst(s: &str, st: Stage) -> Result<(File, u8, u8), String> {
    let (reg, m) = match s.split_once('.') {
        Some((r, m)) => (r, Some(m)),
        None => (s, None),
    };
    let (f, i) = parse_reg(reg, st)?;
    let mask = match m {
        None => 0xF,
        Some(m) => {
            let mut mask = 0u8;
            for c in m.chars() {
                mask |= 1 << comp(c).ok_or_else(|| format!("bad write mask '{}'", s))?;
            }
            mask
        }
    };
    Ok((f, i, mask))
}

fn parse_src(s: &str, st: Stage) -> Result<Src, String> {
    let (negate, s) = match s.strip_prefix('-') {
        Some(r) => (true, r.trim()),
        None => (false, s),
    };
    let (reg, sw) = match s.split_once('.') {
        Some((r, m)) => (r, Some(m)),
        None => (s, None),
    };
    let (file, index) = parse_reg(reg, st)?;
    let swizzle = match sw {
        None => [0, 1, 2, 3],
        Some(m) => {
            let cs: Vec<u8> = m.chars().map(comp).collect::<Option<Vec<u8>>>().ok_or_else(|| format!("bad swizzle '{}'", s))?;
            match cs.len() {
                1 => [cs[0]; 4],
                2 => [cs[0], cs[1], cs[1], cs[1]],
                3 => [cs[0], cs[1], cs[2], cs[2]],
                4 => [cs[0], cs[1], cs[2], cs[3]],
                _ => return Err(format!("bad swizzle '{}'", s)),
            }
        }
    };
    Ok(Src { file, index, swizzle, negate })
}

/// Pixel arithmetic precision: 12-bit fixed point, steps of 1/256, [-8, 8].
#[inline]
pub fn fixed12(x: f32) -> f32 {
    // Round to the nearest 1/256 with the float-magic trick (1.5 * 2^23):
    // adding it pushes the fraction out of the mantissa. Ties go to even.
    const MAGIC: f32 = 12_582_912.0;
    let v = (x * 256.0).clamp(-2048.0, 2048.0);
    ((v + MAGIC) - MAGIC) * (1.0 / 256.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_match_table() {
        for (_, op, n) in OPS {
            assert_eq!(op.sources(), *n);
        }
    }

    #[test]
    fn round_trip() {
        let p = assemble("vs.1\n m4x4 oPos, v0, c0 ; transform\n mov oT0.xy, v1\n mul_sat oD0, v2, -c4.x\n").unwrap();
        assert_eq!(p.code.len(), 6);
        let words = p.encode();
        let q = Program::decode(&words).unwrap();
        assert_eq!(p.code, q.code);
        assert!(q.code[5].saturate && q.code[5].src[1].negate && q.code[5].src[1].swizzle == [0; 4]);
    }

    #[test]
    fn pixel_limits() {
        let mut s = String::from("ps.1\n");
        for _ in 0..17 {
            s.push_str("add r0, r0, c0\n");
        }
        assert!(assemble(&s).is_err());
        assert!(assemble("ps.1\ntexld r0, t0, s0\nmul r0, r0, v0").is_ok());
        assert!(assemble("vs.1\ntexld r0, t0, s0").is_err());
    }

    #[test]
    fn precision() {
        assert_eq!(fixed12(9.0), 8.0);
        assert_eq!(fixed12(0.5 + 1.0 / 1024.0), 0.5);
    }
}
