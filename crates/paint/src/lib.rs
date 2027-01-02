//! Paints the picture of a day, in layers. Numbers go in and pixels come out, and nothing else.
//!
//! The same day gives the same picture for ever, on every computer, so only its number is kept. That is
//! why there is no `sin` from the standard library here: its last digits differ between systems.
//! Changing what comes out changes pictures that people already have. Add a technique or a palette for
//! days to come instead.
mod draw;
mod marks;
mod scene;

pub use draw::{Canvas, Pixel};
pub use marks::{Layer, LAYERS};
pub use scene::{Scene, Technique};

/// How much wider than high a picture is.
pub const SHAPE: f32 = 2.5;

/// What a picture with this many layers looks like when it is this wide.
pub fn picture(scene: &Scene, width: u32, layers: u8) -> Canvas {
    // The hairs of a brush need a few pixels, so a small one is painted larger first. The other techniques
    // have soft edges already.
    let times = if width < 600 && scene.technique == Technique::Brush { 2 } else { 1 };
    let mut c = Canvas::new(width * times, scene.ground());
    c.add(&Layer::sketch(scene, c.width), 0..usize::MAX);
    for i in 0..layers.min(LAYERS) {
        c.add(&Layer::new(scene, c.width, i), 0..usize::MAX);
    }
    if times == 2 {
        c.halved()
    } else {
        c
    }
}
