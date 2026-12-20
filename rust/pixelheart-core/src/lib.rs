pub mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets_generated.rs"));
}

pub mod backbuffer;
pub mod flow_grid;
pub mod helpers;
pub mod qr;
pub mod suncalc;
pub mod viz;

pub const MATRIX_WIDTH: usize = 64;
pub const MATRIX_HEIGHT: usize = 32;
