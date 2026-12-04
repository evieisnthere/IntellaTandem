//! PIP: Inside the Tandem. A chrome marble with a face rolls around the
//! console's own mainboard: four zones built from its parts (the clock, the
//! disc drive, the Lumen GPU, the pad port), marble runs, loose physics
//! marbles to knock about, and the console's history kept in an archive.

mod audio;
mod game;
mod gfx;
mod lcd;
mod levels;
mod mesh;
mod physics;
mod player;
mod world;

tandem::main!(game::run);
