//! Lumen Prix: an arcade anti-gravity racer for the Intella Tandem.
//!
//! One circuit, the Harbour Loop, raced over three laps against five league
//! pilots. Built to show the console off: the track streams from the disc
//! through the Conduit as you drive, the craft are chrome (sphere-mapped
//! vertex and pixel programs), fog and neon are done in the pixel pipeline,
//! and the music streams from disc into a looping Chorus voice.

mod craft;
mod gfx;
mod race;
mod stream;
mod world;

tandem::main!(race::run);
