//! ROLLOUT: an endless downhill marble run. A chrome marble rolls down a
//! neon track that never ends, built row by row as you go: gaps and ramps,
//! holes, blocks, narrow bridges and boost strips, faster and harder with
//! every zone. One mistake and it's over; how far can you get?

mod game;
mod ball;
mod gfx;
mod mesh;
mod track;

tandem::main!(game::run);
