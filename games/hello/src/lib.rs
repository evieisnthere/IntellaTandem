//! The smallest Tandem game: a spinning, textured triangle over a pulsing
//! background, and a tone on button I.

use tandem::cmd;
use tandem::gpu::{Fifo, Program, Texture};
use tandem::math::Mat4;
use tandem::sound::Sample;
use tandem::{buttons, Pad};

const VS: &str = "vs.1
m4x4 oPos, v0, c0
mov oT0.xy, v1
mov oD0, v2";

const PS: &str = "ps.1
texld r0, t0, s0
mul r0, r0, v0";

#[repr(C)]
struct Vertex {
    pos: [f32; 3],
    uv: [f32; 2],
    color: u32,
}

tandem::main!(run);

fn run() {
    tandem::log("hello from the Tandem");
    let mut fifo = Fifo::new(64 * 1024);
    let vs = Program::assemble(VS);
    let ps = Program::assemble(PS);
    let checker: Vec<u32> = (0..64 * 64)
        .map(|i| if ((i % 64) / 8 + (i / 64) / 8) % 2 == 0 { 0xFFFFFFFF } else { 0xFF4060A0 })
        .collect();
    let tex = Texture::argb(6, 6, &checker);
    let verts = [
        Vertex { pos: [0.0, 0.8, 0.0], uv: [0.5, 0.0], color: 0xFF5AE8D6 },
        Vertex { pos: [-0.7, -0.6, 0.0], uv: [0.0, 1.0], color: 0xFFFFC060 },
        Vertex { pos: [0.7, -0.6, 0.0], uv: [1.0, 1.0], color: 0xFFFF7080 },
    ];
    let tone: Vec<i16> = (0..24000)
        .map(|i| {
            let t = i as f32 / 48000.0;
            ((t * 587.33 * std::f32::consts::TAU).sin() * (1.0 - t * 2.0).max(0.0) * 12000.0) as i16
        })
        .collect();
    let tone = Sample::pcm16(&tone, 48000);
    let mut prev = Pad::default();
    loop {
        let pad = Pad::read();
        if pad.pressed(&prev, buttons::I) {
            tone.play(0, false, 0);
        }
        prev = pad;
        // III: burn CPU time, to see the frame budget at work
        if pad.held(buttons::III) {
            let mut x = 1u32;
            for i in 0..4_000_000u32 {
                x = x.wrapping_mul(1664525).wrapping_add(i);
            }
            if x == 7 {
                tandem::log("unlikely");
            }
        }
        let t = tandem::frame() as f32 / 60.0;
        let m = Mat4::scale(tandem::math::vec3(0.75, 1.0, 1.0)) * Mat4::rotate_z(t) * Mat4::translate(tandem::math::vec3(0.0, 0.0, 0.5));
        let pulse = (t.sin() * 0.5 + 0.5) * 40.0;
        let b = &mut fifo.cmds;
        b.clear_target(cmd::CLEAR_COLOR | cmd::CLEAR_DEPTH, tandem::gpu::rgb(10, 14, 30 + pulse as u8), 1.0)
            .vprog(vs.addr(), vs.len())
            .pprog(ps.addr(), ps.len())
            .vconst(0, &m.rows())
            .vformat(24, &[(0, cmd::ATTR_F32X3, 0), (1, cmd::ATTR_F32X2, 12), (2, cmd::ATTR_U8X4N, 20)]);
        tex.bind(b, 0, cmd::TEX_BILINEAR);
        b.draw(cmd::PRIM_TRIANGLES, verts.as_ptr() as u32, 3).flip();
        fifo.submit();
        tandem::vsync();
    }
}
