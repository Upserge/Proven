//! Paints the surfaces of the window the way four kinds of artists would: a woodblock print, a risograph print,
//! a woven cloth and a canvas of brush dabs. Each picture is painted once, for the exact size in which it is
//! shown, and after that only copied.
use std::f32::consts::{PI, TAU};

pub type Rgb = [f32; 3];
pub type Pixel = [u8; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Technique {
    /// Colour wiped over a block by hand (bokashi), with the grain of the wood in it.
    Woodblock,
    /// Dots of a few see-through inks, each printed a little beside the others.
    Halftone,
    /// Threads over and under each other. Colours meet in square steps (ordered dithering).
    Weave,
    /// Short strokes of unmixed colours next to each other, in thick paint that catches the light.
    Dabs,
}

/// What is painted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Motif {
    /// A whole picture. No text may stand on it.
    Scene,
    /// Only colour, from one side to the other, in paints that the words on it can be read on.
    Ground,
    /// Colour that moves, while Claude works. The number goes from 0 to 1 and begins again.
    Moving(f32),
}

/// Something to paint. Sizes are in pixels of the screen; `scale` is how many of them make one of the window's.
#[derive(Debug, Clone, PartialEq)]
pub struct Work {
    pub technique: Technique,
    pub motif: Motif,
    pub width: usize,
    pub height: usize,
    pub scale: f32,
    pub paints: Vec<Rgb>,
    /// The paper, cloth or canvas.
    pub paper: Rgb,
    pub dark: bool,
}

pub fn rgb(hex: u32) -> Rgb {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8].map(f32::from)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn times(a: Rgb, k: f32) -> Rgb {
    a.map(|c| c * k)
}

fn pixel(c: Rgb) -> Pixel {
    c.map(|v| (v + 0.5) as u8)
}

fn luminance(c: Rgb) -> f32 {
    let line = |v: f32| {
        let v = v / 255.0;
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * line(c[0]) + 0.7152 * line(c[1]) + 0.0722 * line(c[2])
}

/// The contrast of two colours, as WCAG counts it.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

/// The paints, each thinned with the colour below it until all the words can be read on it. `most` is how much
/// of a paint may be left at most. Paints of which little would be left only make the others dull, so they are
/// left out.
pub fn thinned(paints: &[Rgb], below: Rgb, words: &[Rgb], most: f32) -> Vec<Rgb> {
    let fits = |c: Rgb| words.iter().all(|w| contrast(c, *w) >= 5.0_f32.min(contrast(below, *w)));
    let strongest = |p: &Rgb| {
        let t = (0..=40).map(|i| most * (1.0 - i as f32 / 40.0)).find(|t| fits(mix(below, *p, *t)));
        t.filter(|t| *t >= most * 0.3).map(|t| mix(below, *p, t))
    };
    let mut left: Vec<Rgb> = paints.iter().filter_map(strongest).collect();
    while left.len() < 2 {
        left.push(below);
    }
    left
}

/// What to paint a ground with, so that the words on it can be read.
pub fn for_words(technique: Technique, paints: &[Rgb], below: Rgb, words: &[Rgb]) -> Vec<Rgb> {
    let dark = luminance(below) <= 0.18;
    let most = if dark { 0.38 } else { 0.5 };
    match technique {
        // Each ink keeps its place. On a dark ground there is only one, the palest.
        Technique::Halftone if dark => thinned(&paints[3..4], below, words, most),
        Technique::Halftone => paints[..2].iter().map(|p| thinned(&[*p], below, words, most)[0]).collect(),
        _ => thinned(paints, below, words, most),
    }
}

// ---- Chance that is the same each time ----

// The numbers that mix best are known: these are from xxHash by Yann Collet, and from hash-prospector by
// Chris Wellons.
fn hash(a: i32, b: i32, seed: u32) -> u32 {
    let mut h = (a as u32).wrapping_mul(0x9E37_79B1)
        ^ (b as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

/// 0 to 1.
fn chance(a: i32, b: i32, seed: u32) -> f32 {
    (hash(a, b, seed) >> 8) as f32 / 16_777_216.0
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Soft hills between 0 and 1.
fn noise(x: f32, y: f32, seed: u32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let (tx, ty) = (smooth(x - ix), smooth(y - iy));
    let (ix, iy) = (ix as i32, iy as i32);
    let at = |dx, dy| chance(ix + dx, iy + dy, seed);
    let (top, low) = (at(0, 0) + (at(1, 0) - at(0, 0)) * tx, at(0, 1) + (at(1, 1) - at(0, 1)) * tx);
    top + (low - top) * ty
}

/// A row of `noise`, much faster than one by one: each hill is wider than a pixel.
fn noise_row(out: &mut [f32], step: f32, y: f32, seed: u32) {
    let iy = y.floor();
    let ty = smooth(y - iy);
    let down = |ix: i32| {
        let (a, b) = (chance(ix, iy as i32, seed), chance(ix, iy as i32 + 1, seed));
        a + (b - a) * ty
    };
    let (mut ix, mut from) = (0, 0);
    let mut a = down(0);
    while from < out.len() {
        let to = (((ix + 1) as f32 / step).ceil() as usize).clamp(from + 1, out.len());
        let b = down(ix + 1);
        for (i, v) in out[from..to].iter_mut().enumerate() {
            let t = ((from + i) as f32 * step - ix as f32).clamp(0.0, 1.0);
            *v = a + (b - a) * t * t * (3.0 - 2.0 * t);
        }
        (a, from, ix) = (b, to, ix + 1);
    }
}

// ---- Colours in a row ----

struct Ramp(Vec<Rgb>);

impl Ramp {
    const STEPS: usize = 1024;

    /// The stops are where each paint is pure.
    fn new(paints: &[Rgb], stops: &[f32]) -> Self {
        let at = |t: f32| {
            let i = stops.iter().rposition(|s| *s <= t).unwrap_or(0).min(paints.len().saturating_sub(2));
            let (a, b) = (stops[i], stops[i + 1]);
            mix(paints[i], paints[i + 1], smooth((t - a) / (b - a)))
        };
        Self((0..Self::STEPS).map(|i| at(i as f32 / (Self::STEPS - 1) as f32)).collect())
    }

    fn even(paints: &[Rgb]) -> Self {
        let last = (paints.len() - 1) as f32;
        Self::new(paints, &(0..paints.len()).map(|i| i as f32 / last).collect::<Vec<_>>())
    }

    fn at(&self, t: f32) -> Rgb {
        self.0[((t * Self::STEPS as f32) as usize).min(Self::STEPS - 1)]
    }
}

/// Paints the rows on all processors. Each gets its own part of the picture, and paints the same as one would.
fn in_rows(w: &Work, rows: impl Fn(usize, &mut [Pixel]) + Sync) -> Vec<Pixel> {
    let mut out = vec![[0; 3]; w.width * w.height];
    let parts =
        if out.len() < 60_000 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()) };
    let high = w.height.div_ceil(parts).max(1);
    if parts == 1 {
        rows(0, &mut out);
        return out;
    }
    std::thread::scope(|s| {
        for (i, part) in out.chunks_mut(high * w.width).enumerate() {
            let rows = &rows;
            s.spawn(move || rows(i * high, part));
        }
    });
    out
}

impl Work {
    pub fn paint(&self) -> Vec<Pixel> {
        if self.width == 0
            || self.height == 0
            || self.paints.len() < if self.motif == Motif::Scene { 4 } else { 2 }
        {
            return vec![pixel(self.paper); self.width * self.height];
        }
        match self.technique {
            Technique::Woodblock => self.woodblock(),
            Technique::Halftone => self.halftone(),
            Technique::Weave => self.weave(),
            Technique::Dabs => self.dabs(),
        }
    }

    /// How far along its colours a place is, for what is no scene.
    fn along(&self, x: f32, y: f32) -> f32 {
        let (u, v) = (x / self.width as f32, y / self.height as f32);
        match self.motif {
            Motif::Moving(p) => 0.5 - 0.5 * (TAU * (u - p)).cos(),
            _ if self.height > self.width => (v * 0.85 + u * 0.15).clamp(0.0, 1.0),
            _ => (u * 0.85 + v * 0.15).clamp(0.0, 1.0),
        }
    }

    /// How strongly the material shows. Less behind words.
    fn strength(&self) -> f32 {
        if self.motif == Motif::Ground {
            0.3
        } else {
            1.0
        }
    }

    /// Behind words the material may only move away from them: lighter where they are dark, and the other way.
    /// This is 1, -1, or 0 where there are no words.
    fn away(&self) -> f32 {
        if self.motif != Motif::Ground {
            0.0
        } else if luminance(self.paper) > 0.18 {
            1.0
        } else {
            -1.0
        }
    }

    // ---- Woodblock ----

    fn woodblock(&self) -> Vec<Pixel> {
        let (w, h, s) = (self.width, self.height, self.scale);
        let scene = self.motif == Motif::Scene;
        let ramp = if scene {
            // The sky is wiped darkest at its top, and the red is a narrow band.
            let stops: &[f32] = if self.paints.len() == 5 {
                &[0.0, 0.34, 0.62, 0.84, 1.0]
            } else {
                &[0.0, 0.3, 0.6, 0.78, 0.92, 1.0]
            };
            Ramp::new(&self.paints, stops)
        } else {
            Ramp::even(&self.paints)
        };
        let horizon = h as f32 * 0.80;
        // The glow is over by the time the hills begin.
        let low = h as f32 * 0.68;
        let hills = if scene { self.hills(horizon) } else { Vec::new() };
        let looks: Vec<Vec<[u32; 3]>> = hills
            .iter()
            .map(|l| {
                (0..256).map(|i| mix(l.crest, l.foot, smooth(i as f32 / 255.0)).map(|v| v as u32)).collect()
            })
            .collect();
        let least = hills.iter().flat_map(|l| &l.top).fold(f32::MAX, |a, b| a.min(*b));
        let speck: Vec<f32> = (0..8192).map(|i| chance(i, 7, 3) - 0.5).collect();
        let strong = self.strength();
        let (mx, my, mr) = (w as f32 * 0.79, h as f32 * 0.17, 34.0 * s);
        let moon = if self.dark {
            mix(self.paints[5.min(self.paints.len() - 1)], [255.0; 3], 0.55)
        } else {
            mix(self.paints[2], [255.0; 3], 0.75)
        };
        // In 256ths, because whole numbers are much faster here.
        let whole: Vec<[u16; 3]> = ramp.0.iter().map(|c| c.map(|v| v as u16)).collect();
        // How far along the colours each column is. In a scene only the height counts.
        let along: Vec<f32> = (0..w).map(|x| if scene { 0.0 } else { self.along(x as f32, 0.0) }).collect();
        in_rows(self, |first, out| {
            let (mut hand, mut wood, mut fine) = (vec![0.0; w], vec![0.0; w], vec![0.0; w]);
            let (mut step, mut ink) = (vec![0_i32; w], vec![0_i32; w]);
            for (row, line) in out.chunks_exact_mut(w).enumerate() {
                let y = (first + row) as f32;
                let ly = y / s;
                noise_row(&mut hand, 0.006 / s, ly * 0.045, 11);
                noise_row(&mut wood, 0.0035 / s, ly * 0.022, 12);
                noise_row(&mut fine, 0.012 / s, ly * 0.75, 13);
                let by = hash(0, y as i32, 5) as usize % (speck.len() / 2);
                let (down, wipe) =
                    if scene { (y / low, 0.10) } else { (self.along(0.0, y) - self.along(0.0, 0.0), 0.12) };
                let last = Ramp::STEPS as f32 - 1.0;
                for ((to, hand), x) in step.iter_mut().zip(&hand).zip(&along) {
                    *to = ((down + x + (hand - 0.5) * wipe) * last).max(0.0).min(last) as i32;
                }
                for (((to, wood), fine), speck) in
                    ink.iter_mut().zip(&wood).zip(&fine).zip(speck[by..].iter().cycle())
                {
                    // The rings of the tree: where the wood is as old, it took as much ink.
                    let age = wood * 13.0;
                    let ring = (age - age as i32 as f32 - 0.5).abs() * 2.0;
                    let ring = ring * ring * ring * ring;
                    *to = ((1.0 + strong * ((fine - 0.5) * 0.085 - ring * 0.085 + speck * 0.035)).min(1.06)
                        * 256.0) as i32;
                }
                for ((p, step), ink) in line.iter_mut().zip(&step).zip(&ink) {
                    *p = whole[*step as usize & (Ramp::STEPS - 1)]
                        .map(|c| ((u32::from(c) * *ink as u32) >> 8).min(255) as u8);
                }
                if scene && (y - my).abs() < mr + 1.0 {
                    let from = (mx - mr - 1.0).max(0.0) as usize;
                    for x in from..((mx + mr + 2.0) as usize).min(w) {
                        let far = ((x as f32 - mx).powi(2) + (y - my).powi(2)).sqrt();
                        let a = (mr - far + 0.5).clamp(0.0, 1.0) * (0.95 - 0.25 * smooth((y - my) / mr));
                        line[x] = pixel(mix(
                            line[x].map(f32::from),
                            times(moon, 1.0 + (fine[x] - 0.5) * 0.05).map(|v| v.min(255.0)),
                            a,
                        ));
                    }
                }
                if y + 1.0 > least {
                    // The nearest first: what it hides is not painted.
                    for (x, p) in line.iter_mut().enumerate() {
                        let mut left = 256;
                        let mut c = [0; 3];
                        for (l, look) in hills.iter().zip(&looks).rev() {
                            let deep = y - l.top[x] + 0.5;
                            if deep > 0.0 {
                                let part = left.min((deep * 256.0) as u32);
                                let look = look[((deep / l.fade * 255.0) as usize).min(255)];
                                for i in 0..3 {
                                    c[i] += look[i] * part;
                                }
                                left -= part;
                                if left == 0 {
                                    break;
                                }
                            }
                        }
                        if left < 256 {
                            let ink = (256.0 + (fine[x] - 0.5) * 25.6) as u32;
                            for i in 0..3 {
                                p[i] = ((((c[i] >> 8) * ink) >> 8) + ((u32::from(p[i]) * left) >> 8)).min(255)
                                    as u8;
                            }
                        }
                    }
                    for l in hills.last().iter().flat_map(|l| &l.lamps) {
                        let (dx, dy) = (1.6 * s, 2.2 * s);
                        if (y - l.1).abs() <= dy {
                            for p in &mut line[(l.0 - dx).max(0.0) as usize..((l.0 + dx) as usize + 1).min(w)]
                            {
                                *p = pixel(l.2);
                            }
                        }
                    }
                }
            }
        })
    }

    /// Ranges of hills, the farthest first. Each fades into mist at its foot.
    fn hills(&self, horizon: f32) -> Vec<Hills> {
        let (h, s) = (self.height as f32, self.scale);
        let p = &self.paints;
        let night = if self.dark { times(p[0], 0.8) } else { mix(p[0], rgb(0x0d2340), 0.72) };
        let glow = p[p.len() - 2];
        let high = h * 0.20;
        (0..4_u32)
            .map(|i| {
                let near = i as f32 / 3.0;
                let base = horizon - high * 0.15 + (h - horizon) * near * 0.85;
                let wide = (420.0 - 180.0 * near) * s;
                let tall = high * (1.05 - 0.62 * near);
                let top: Vec<f32> = (0..self.width)
                    .map(|x| {
                        let u = x as f32 / wide + 3.7 * i as f32;
                        // Steep to a few peaks, and rough all the way.
                        let peak = 1.0 - (2.0 * noise(u, 0.5, 40 + i) - 1.0).abs();
                        let rough = noise(u * 5.0, 0.5, 50 + i) * 0.18 + noise(u * 17.0, 0.5, 60 + i) * 0.06;
                        let trees = if i == 3 {
                            (noise(x as f32 / (2.6 * s), 0.5, 77) * 7.0
                                + noise(x as f32 / (9.0 * s), 0.5, 78) * 7.0)
                                * s
                        } else {
                            0.0
                        };
                        base - tall * (peak * peak * 0.9 + rough) - trees
                    })
                    .collect();
                let crest = mix(mix(p[1], glow, 0.22), night, 0.25 + 0.75 * near);
                let foot = if i == 3 { night } else { mix(crest, glow, 0.55 - 0.3 * near) };
                let lamps = (0..if i == 3 { self.width as i32 / (70.0 * s) as i32 } else { 0 })
                    .filter(|n| chance(*n, 1, 90) > 0.45)
                    .map(|n| {
                        let x = ((n as f32 + 0.6 * chance(n, 2, 91)) * 70.0 * s).min(self.width as f32 - 1.0);
                        (
                            x,
                            top[x as usize] + (17.0 + 12.0 * chance(n, 3, 92)) * s,
                            if self.dark { p[p.len() - 1] } else { rgb(0xffd58a) },
                        )
                    })
                    .collect();
                Hills { top, crest, foot, fade: tall * 0.9 + 20.0 * s, lamps }
            })
            .collect()
    }

    // ---- Halftone ----

    fn halftone(&self) -> Vec<Pixel> {
        let (w, h, s) = (self.width as f32, self.height as f32, self.scale);
        let p = &self.paints;
        let ground = self.motif == Motif::Ground;
        let cell = if matches!(self.motif, Motif::Moving(_)) { 5.0 } else { 6.5 } * s;
        // Each ink has its own angle, or the dots make a pattern of their own together.
        let screens: Vec<Screen> = [
            (0, 75.0_f32, 1.7, -1.2),
            (1, 0.0, 0.0, 0.0),
            (2, 15.0, -1.5, 1.6),
            (if self.dark { 3 } else { 4 }, 45.0, 1.0, 2.0),
        ]
        .iter()
        // Two inks on a dark ground turn to mud.
        .filter(|(i, ..)| *i < if self.away() < 0.0 { 1 } else { p.len() })
        .map(|(i, turn, x, y)| Screen {
            ink: p[*i],
            cos: turn.to_radians().cos() / cell,
            sin: turn.to_radians().sin() / cell,
            off: (x * s, y * s),
        })
        .collect();
        let m = w.min(h);
        // Lighter to one side, and nothing beside it.
        let disc = |cx: f32, cy: f32, r: f32, way: f32| Shape::Disc { x: cx, y: cy, r, way };
        let shapes: [Vec<Shape>; 4] = if self.motif == Motif::Scene {
            [
                vec![disc(w * 0.80, h * 0.20, m * 0.46, 1.0)],
                vec![disc(w * 0.10, h * 0.86, m * 0.52, -1.0), disc(w * 0.97, h * 0.66, m * 0.20, 1.0)],
                vec![disc(w * 0.56, h * 0.33, m * 0.19, -1.0), Shape::Sea],
                vec![disc(w * 0.30, h * 0.08, m * 0.16, 1.0), Shape::Shore],
            ]
        } else {
            [
                vec![Shape::Across(0.0, 0.8)],
                vec![Shape::Across(0.7, -0.7)],
                if ground { vec![] } else { vec![Shape::Across(0.5, -1.0)] },
                vec![],
            ]
        };
        let sea: Vec<f32> = (0..self.width)
            .map(|x| x as f32)
            .map(|x| h * 0.84 + (x / (95.0 * s)).sin() * 9.0 * s + (x / (41.0 * s) + 1.0).sin() * 3.0 * s)
            .collect();
        let shore: Vec<f32> =
            (0..self.width).map(|x| h * 0.77 + (x as f32 / (120.0 * s) + 2.0).sin() * 14.0 * s).collect();
        let along: Vec<f32> = (0..self.width).map(|x| x as f32).collect();
        // How much of an ink is wanted along a row, and from where to where there is any.
        let want = |f: &mut [f32], k: usize, y: f32| -> (usize, usize) {
            let (mut from, mut to) = (f.len(), 0);
            f.fill(0.0);
            for shape in &shapes[k] {
                let (a, b) = match *shape {
                    Shape::Disc { x: cx, y: cy, r, way } => {
                        let dy = (y - cy) / r;
                        let half = (1.0 - dy * dy).max(0.0).sqrt() * r;
                        if half <= 0.0 {
                            continue;
                        }
                        let (a, b) = ((cx - half).max(0.0) as usize, ((cx + half) as usize + 1).min(f.len()));
                        if a >= b {
                            continue;
                        }
                        let (base, step) = (0.55 + way * (dy * 0.38 - cx / r * 0.22), way * 0.22 / r);
                        for (v, x) in f[a..b].iter_mut().zip(&along[a..b]) {
                            *v = v.max((base + step * x).clamp(0.06, 1.0));
                        }
                        (a, b)
                    }
                    Shape::Sea => {
                        if y < h * 0.84 - 12.0 * s {
                            continue;
                        }
                        for (v, top) in f.iter_mut().zip(&sea) {
                            let deep = y - top;
                            *v = v.max(if deep > 0.0 { (0.30 + deep / (h * 0.2)).min(0.95) } else { 0.0 });
                        }
                        (0, f.len())
                    }
                    Shape::Shore => {
                        if y < h * 0.77 - 14.0 * s || y > h * 0.93 + 14.0 * s {
                            continue;
                        }
                        for (v, top) in f.iter_mut().zip(&shore) {
                            let deep = (y - top) / h;
                            *v = v.max(if deep > 0.0 && deep < 0.16 { 0.55 - deep * 2.94 } else { 0.0 });
                        }
                        (0, f.len())
                    }
                    Shape::Across(at, by) => {
                        for (x, v) in f.iter_mut().enumerate() {
                            *v = (at + by * self.along(x as f32, y)).max(0.0);
                        }
                        (0, f.len())
                    }
                };
                (from, to) = (from.min(a), to.max(b));
            }
            (from, to)
        };
        let speck: Vec<f32> = (0..8192).map(|i| 1.0 - 1.575 * (chance(i, 9, 4) - 0.72).max(0.0)).collect();
        let strong = if ground {
            0.75
        } else if self.dark {
            0.93
        } else {
            0.84
        };
        let uneven = if self.dark { 0.08 } else { 0.16 };
        in_rows(self, |first, out| {
            let (mut drum, mut f) = (vec![0.0; self.width], vec![0.0; self.width]);
            let mut planes = [0; 3].map(|_: i32| vec![0.0_f32; self.width]);
            for (row, line) in out.chunks_exact_mut(self.width).enumerate() {
                let y = (first + row) as f32;
                noise_row(&mut drum, 0.02 / s, y / s * 0.03, 21);
                let by = hash(1, y as i32, 6) as usize % 1024;
                for (plane, c) in planes.iter_mut().zip(self.paper) {
                    plane.fill(c);
                }
                for (k, a) in screens.iter().enumerate() {
                    // The print of each ink lies a little beside the others.
                    let (a_x, py) = (a.off.0, y - a.off.1);
                    let (from, to) = want(&mut f, k, py);
                    if from >= to {
                        continue;
                    }
                    let (u0, v0) = (py * a.sin - a_x * a.cos + 4096.0, py * a.cos + a_x * a.sin + 4096.0);
                    for (f, x) in f[from..to].iter_mut().zip(&along[from..to]) {
                        let (u, v) = (x * a.cos + u0, v0 - x * a.sin);
                        let (du, dv) = (u - u as i32 as f32 - 0.5, v - v as i32 as f32 - 0.5);
                        // At 1 the dots cover everything.
                        let edge = ((*f * 0.5).sqrt() - (du * du + dv * dv).sqrt()) * cell + 0.5;
                        *f = if *f > 0.0 { edge.clamp(0.0, 1.0) } else { 0.0 };
                    }
                    // The drum never inks evenly, and some specks stay dry.
                    if ground {
                        f[from..to].iter_mut().for_each(|f| *f *= strong);
                    } else {
                        for ((f, drum), dry) in f[from..to]
                            .iter_mut()
                            .zip(&drum[from..to])
                            .zip(speck[(by + k * 977 + from) % 4096..].iter().cycle())
                        {
                            *f *= (strong + (drum - 0.5) * uneven) * dry;
                        }
                    }
                    for (plane, ink) in planes.iter_mut().zip(a.ink) {
                        for (c, on) in plane[from..to].iter_mut().zip(&f[from..to]) {
                            *c = if ground {
                                *c + (ink - *c) * on
                            } else if self.dark {
                                *c + (255.0 - *c) * on * (ink / 255.0)
                            } else {
                                *c * (1.0 - on * (1.0 - ink / 255.0))
                            };
                        }
                    }
                }
                let [red, green, blue] = &planes;
                for (((p, r), g), b) in line.iter_mut().zip(red).zip(green).zip(blue) {
                    *p = [*r as i32 as u8, *g as i32 as u8, *b as i32 as u8];
                }
            }
        })
    }

    // ---- Weave ----

    fn weave(&self) -> Vec<Pixel> {
        let size =
            ((if self.motif == Motif::Scene { 5.0 } else { 4.0 }) * self.scale).round().max(3.0) as usize;
        let (across, down) = (self.width.div_ceil(size), self.height.div_ceil(size));
        let p = &self.paints;
        let n = p.len();
        let strong = self.strength();
        // Which thread is on top in each place.
        let cloth: Vec<Rgb> = match self.motif {
            Motif::Scene => {
                let mut cloth = vec![self.paper; across * down];
                let (mut left, mut strip) = (0, 0);
                while left < across {
                    let wide = [14, 5, 22, 9, 30, 7, 17][strip % 7];
                    let (mut top, mut part) = (-((hash(strip as i32, 0, 31) % 40) as i32), 0);
                    let mut from = hash(strip as i32, 1, 31) as usize % n;
                    while top < down as i32 {
                        let long = 18 + (hash(strip as i32, part, 32) % 46) as i32;
                        let to = (from + 1 + hash(strip as i32, part, 33) as usize % (n - 1)) % n;
                        for y in top.max(0)..(top + long).min(down as i32) {
                            let t = (y - top) as f32 / long as f32;
                            for x in left..(left + wide).min(across) {
                                let c = if smooth(t) > bayer(x, y as usize) { p[to] } else { p[from] };
                                cloth[y as usize * across + x] = c;
                            }
                        }
                        (top, part, from) = (top + long, part + 1, to);
                    }
                    (left, strip) = (left + wide, strip + 1);
                }
                cloth
            }
            _ => (0..down * across)
                .map(|i| {
                    let (x, y) = (i % across, i / across);
                    let t = self.along((x * size) as f32, (y * size) as f32) * (n - 1) as f32;
                    let k = (t as usize).min(n - 2);
                    if t - k as f32 > bayer(x, y) {
                        p[k + 1]
                    } else {
                        p[k]
                    }
                })
                .collect(),
        };
        // A thread is round, and goes under the next one at its ends.
        let mid = (size - 1) as f32 / 2.0;
        let round = |along: usize, over: usize| {
            let (a, o) = ((along as f32 - mid) / (mid + 0.5), (over as f32 - mid) / (mid + 0.5));
            let lit = 1.05 - 0.17 * o * o - 0.05 * o - 0.20 * a.powi(4);
            1.0 + (lit - 1.0 + self.away() * 0.16) * strong
        };
        let lit: Vec<f32> = (0..2 * size * size)
            .map(|i| {
                let (kind, y, x) = (i / (size * size), i / size % size, i % size);
                if kind == 0 {
                    round(y, x)
                } else {
                    round(x, y) * (1.0 - if self.away() == 0.0 { 0.07 } else { 0.0 })
                }
            })
            .collect();
        in_rows(self, |first, out| {
            for (row, line) in out.chunks_exact_mut(self.width).enumerate() {
                let y = first + row;
                let (cy, iy) = (y / size, y % size);
                let threads = &cloth[cy * across..][..across];
                for (cx, cell) in line.chunks_mut(size).enumerate() {
                    let lit = &lit[((cx + cy) % 2 * size + iy) * size..][..size];
                    // Wool is never dyed quite evenly.
                    let c = times(
                        threads[cx],
                        1.0 + (chance(cx as i32, cy as i32, 34) - 0.5 + self.away() * 0.5) * 0.10 * strong,
                    );
                    for (p, l) in cell.iter_mut().zip(lit) {
                        *p = pixel(c.map(|v| (v * l).min(255.0)));
                    }
                }
            }
        })
    }

    // ---- Dabs ----

    fn dabs(&self) -> Vec<Pixel> {
        let (w, h, s) = (self.width as f32, self.height as f32, self.scale);
        let ramp = Ramp::even(&self.paints);
        let scene = self.motif == Motif::Scene;
        let small = matches!(self.motif, Motif::Moving(_)) || h < 60.0 * s;
        let strong = self.strength();
        // Evening light through a window: where it falls, and where it does not.
        let light = |x: f32, y: f32| -> f32 {
            if !scene {
                return self.along(x, y);
            }
            let (u, v) = (x / w, y / h);
            let hazy = noise(x / (210.0 * s), y / (170.0 * s), 51) - 0.5;
            // The panes lean, as light on a wall does.
            let (a, b) = ((u - 0.66 + (v - 0.4) * 0.42) / 0.22, (v - 0.40 - (u - 0.6) * 0.22) / 0.42);
            // Two panes wide and four high, like the doors to a garden.
            let pane =
                |q: f32, n: f32| smooth((0.5 - ((q * n).rem_euclid(1.0) - 0.5).abs()) * 18.0 / n - 0.4);
            let inside =
                smooth((1.0 - a.abs()) * 7.0) * smooth((1.0 - b.abs()) * 7.0) * pane(a, 1.0) * pane(b, 2.0);
            let wall = 0.66 + hazy * 0.55 + (v - 0.5) * 0.42 - u * 0.12;
            let t = wall + (0.06 + hazy * 0.35 - wall) * inside * 0.92;
            // The paints go from light to dark, and at night the other way.
            (if self.dark { 1.0 - t * 1.18 } else { t }).clamp(0.0, 1.0)
        };
        let layers: &[(f32, f32, f32)] = if small {
            &[(13.0, 5.0, 1.0), (9.0, 3.6, 1.0)]
        } else {
            &[(46.0, 17.0, 1.0), (27.0, 9.0, 1.0), (17.0, 6.0, 0.55)]
        };
        let layer = |n: &usize| -> Vec<Stroke> {
            let (long, wide, share) = layers[*n];
            let (gx, gy) = (long * 0.52 * s, wide * 0.80 * s);
            let (gx, gy) = ((gx * gy).sqrt() * 1.25, (gx * gy).sqrt() / 1.25);
            let (across, down) = ((w / gx) as i32 + 2, (h / gy) as i32 + 2);
            let seed = 100 + 10 * *n as u32;
            let mut all: Vec<(u32, Stroke)> = (0..across * down)
                .filter(|i| chance(*i, 0, seed) < share)
                .map(|i| {
                    let (x, y) = (
                        ((i % across) as f32 - 0.5 + chance(i, 1, seed)) * gx,
                        ((i / across) as f32 - 0.5 + chance(i, 2, seed)) * gy,
                    );
                    let turn = if small {
                        0.9 + 0.5 * chance(i, 3, seed)
                    } else {
                        0.5 + 1.9 * noise(x / (260.0 * s), y / (230.0 * s), 52)
                            + 0.45 * (chance(i, 3, seed) - 0.5)
                    };
                    let odd = chance(i, 4, seed) - 0.5;
                    // Broken colour: a stroke is never the colour that is there, but beside it, and now and then far off.
                    let off = if chance(i, 5, seed) > 0.90 { odd * 0.85 } else { odd * 0.30 };
                    let c = ramp.at((light(x, y) + off * (0.45 + 0.55 * strong)).clamp(0.0, 1.0));
                    let c = times(c, 1.0 + (chance(i, 6, seed) - 0.5 + self.away() * 0.5) * 0.12 * strong)
                        .map(|v| v.min(255.0) as i16);
                    let kind = (turn.rem_euclid(PI) / PI * TURNS as f32) as usize % TURNS * 3
                        + hash(i, 7, seed) as usize % 3;
                    (
                        hash(i, 8, seed),
                        Stroke { x: x as i32, y: y as i32, stamp: n * TURNS * 3 + kind, colour: c },
                    )
                })
                .collect();
            all.sort_unstable_by_key(|(k, _)| *k);
            all.into_iter().map(|(_, s)| s).collect()
        };
        let numbers: Vec<usize> = (0..layers.len()).collect();
        let strokes: Vec<Stroke> = side_by_side(!small, &numbers, layer).into_iter().flatten().collect();
        // Only the brushes that are used.
        let mut used: Vec<(usize, bool)> = (0..layers.len() * TURNS * 3).map(|i| (i, false)).collect();
        strokes.iter().for_each(|k| used[k.stamp].1 = true);
        let stamps = side_by_side(!small, &used, |(i, used)| {
            let (long, wide, _) = layers[i / (TURNS * 3)];
            used.then(|| {
                Stamp::new(
                    long * s,
                    wide * s,
                    PI * (i / 3 % TURNS) as f32 / TURNS as f32,
                    (i / (TURNS * 3) * 3 + i % 3) as u32,
                    38.0 * strong,
                    self.away(),
                )
            })
        });
        let paper = pixel(ramp.at(0.5));
        in_rows(self, |first, out| {
            let high = (out.len() / self.width) as i32;
            // Each colour by itself, so that the processor can do many pixels at once.
            let mut planes = paper.map(|c| vec![c; out.len()]);
            for k in &strokes {
                let Some(m) = &stamps[k.stamp] else { continue };
                let (left, top) = (k.x - m.size as i32 / 2, k.y - m.size as i32 / 2 - first as i32);
                let (from, to) = ((-left).max(0), (self.width as i32 - left).min(m.size as i32));
                if from >= to {
                    continue;
                }
                for y in (-top).max(0)..(high - top).min(m.size as i32) {
                    let (a, b) = m.rows[y as usize];
                    let (a, b) = (from.max(a), to.min(b));
                    if a >= b {
                        continue;
                    }
                    let at = y as usize * m.size;
                    let (cover, lit) = (
                        &m.cover[at + a as usize..at + b as usize],
                        &m.lit[at + a as usize..at + b as usize],
                    );
                    let under = (top + y) as usize * self.width + (left + a) as usize;
                    for (plane, c) in planes.iter_mut().zip(k.colour) {
                        for ((p, cover), lit) in plane[under..][..cover.len()].iter_mut().zip(cover).zip(lit)
                        {
                            let new = (c + lit).clamp(0, 255);
                            let old = i16::from(*p);
                            // 127 is the most, so that this stays within 16 bits.
                            *p = (old + (((new - old) * cover) >> 7)) as u8;
                        }
                    }
                }
            }
            let [red, green, blue] = &planes;
            for (((p, r), g), b) in out.iter_mut().zip(red).zip(green).zip(blue) {
                *p = [*r, *g, *b];
            }
        })
    }
}

/// Does the same with each of them, on all processors if there is enough to do.
fn side_by_side<T: Sync, R: Send>(much: bool, all: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if !much {
        return all.iter().map(f).collect();
    }
    let parts = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        let f = &f;
        // Every so many, because those next to each other are as much work as each other.
        let each: Vec<_> = (0..parts)
            .map(|n| s.spawn(move || all.iter().skip(n).step_by(parts).map(f).collect::<Vec<R>>()))
            .collect();
        let mut each: Vec<_> = each
            .into_iter()
            .map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e)).into_iter())
            .collect();
        (0..all.len()).filter_map(|i| each[i % parts].next()).collect()
    })
}

/// The same picture with round corners, and what is outside them left open.
pub fn rounded(pixels: &[Pixel], width: usize, round: f32) -> Vec<u8> {
    let high = pixels.len() / width.max(1);
    let round = round.min(width.min(high) as f32 / 2.0);
    let beyond =
        |at: usize, all: usize| (round - (at as f32 + 0.5).min(all as f32 - at as f32 - 0.5)).max(0.0);
    let mut out = vec![255; pixels.len() * 4];
    for (to, p) in out.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
        to[..3].copy_from_slice(p);
    }
    // Only the corners let something through.
    let corner = (round.ceil() as usize).min(width);
    for (y, row) in out.chunks_exact_mut(width.max(1) * 4).enumerate() {
        let dy = beyond(y, high);
        if dy == 0.0 {
            continue;
        }
        for x in (0..corner).chain((width - corner).max(corner)..width) {
            let dx = beyond(x, width);
            if dx > 0.0 {
                let a = (round - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                for c in &mut row[x * 4..][..4] {
                    *c = (f32::from(*c) * a) as u8;
                }
            }
        }
    }
    out
}

struct Hills {
    top: Vec<f32>,
    crest: Rgb,
    foot: Rgb,
    fade: f32,
    lamps: Vec<(f32, f32, Rgb)>,
}

enum Shape {
    Disc {
        x: f32,
        y: f32,
        r: f32,
        way: f32,
    },
    Sea,
    Shore,
    /// From one side to the other: how much at the beginning, and how much more at the end.
    Across(f32, f32),
}

struct Screen {
    ink: Rgb,
    cos: f32,
    sin: f32,
    off: (f32, f32),
}

/// The threshold of a square in an 8 by 8 pattern, which spreads two colours evenly. Bryce Bayer published it
/// in 1973.
fn bayer(x: usize, y: usize) -> f32 {
    let mut v = 0;
    for bit in 0..3 {
        let (a, b) = (x >> bit & 1, y >> bit & 1);
        v = v << 2 | (a ^ b) << 1 | b;
    }
    (v as f32 + 0.5) / 64.0
}

const TURNS: usize = 24;

struct Stroke {
    x: i32,
    y: i32,
    stamp: usize,
    colour: [i16; 3],
}

/// What one stroke of a brush leaves.
struct Stamp {
    size: usize,
    /// How much of what is below it is covered, up to 127.
    cover: Vec<i16>,
    /// How much lighter or darker the thickness of the paint makes it.
    lit: Vec<i16>,
    /// Where each row has any paint.
    rows: Vec<(i32, i32)>,
}

impl Stamp {
    fn new(long: f32, wide: f32, turn: f32, kind: u32, relief: f32, away: f32) -> Self {
        let size = long as usize + 4;
        let (sin, cos) = turn.sin_cos();
        let mid = size as f32 / 2.0;
        let mut cover = vec![0; size * size];
        let mut high = vec![f32::NAN; size * size];
        for (i, (cover, high)) in cover.iter_mut().zip(&mut high).enumerate() {
            let (x, y) = ((i % size) as f32 + 0.5 - mid, (i / size) as f32 + 0.5 - mid);
            // Along the stroke from -1 to 1, and across it.
            let (a, o) = ((x * cos + y * sin) / (long / 2.0), (y * cos - x * sin) / (wide / 2.0));
            // A little more than what is covered, to know the slope at the side.
            if a.abs() > 1.15 || o.abs() > 1.4 {
                continue;
            }
            let hairs = noise((o + 1.0) * 4.5, a * 0.9 + 5.0, 70 + kind) * 0.7
                + noise((o + 1.0) * 10.0, a * 1.5 + 9.0, 80 + kind) * 0.3;
            // Paint is pushed to the sides and to the end.
            *high = hairs + 0.55 * (o * o) + 0.35 * smooth(a);
            let ragged = noise((o + 1.0) * 5.0, 1.5, 90 + kind) * 0.35;
            let edge = (1.0 - o.abs().powi(3) - (a.abs() + ragged * smooth(a * 2.0)).powi(4)) * wide * 0.33;
            *cover = (edge.clamp(0.0, 1.0) * 123.0) as i16;
        }
        // Light from the top left.
        let step = ((wide * 0.07).round() as usize).max(1);
        let slope = wide * 0.14 / (2 * step) as f32;
        let lit = (0..size * size)
            .map(|i| {
                let (x, y) = (i % size, i / size);
                if cover[i] == 0 {
                    return 0;
                }
                let at = |x: usize, y: usize| {
                    let v = high[y.min(size - 1) * size + x.min(size - 1)];
                    if v.is_nan() {
                        high[i]
                    } else {
                        v
                    }
                };
                let d = (at(x + step, y + step) - at(x.saturating_sub(step), y.saturating_sub(step))) * slope;
                let d = d.clamp(-1.0, 1.0);
                ((if away == 0.0 { d } else { d.abs() * away }) * relief) as i16
            })
            .collect();
        let rows = cover
            .chunks_exact(size)
            .map(|row| {
                let a = row.iter().position(|m| *m > 0).unwrap_or(size);
                (a as i32, row.iter().rposition(|m| *m > 0).map_or(a, |b| b + 1) as i32)
            })
            .collect();
        Self { size, cover, lit, rows }
    }
}

/// The paints of each theme that is painted, light and dark.
pub fn paints(theme: usize, dark: bool) -> Option<(Technique, Vec<Rgb>)> {
    let (technique, light, night): (_, &[u32], &[u32]) = match theme {
        5 => (
            Technique::Woodblock,
            &[0x4f86c6, 0x9cc3e8, 0xe9dfe6, 0xf8bfa0, 0xee6f45],
            &[0x05132a, 0x0c2f5e, 0x2a629c, 0x8d6c98, 0xe8744a, 0xffc468],
        ),
        6 => (
            Technique::Halftone,
            &[0xff48b0, 0xffe800, 0x0075bf, 0x6a3da3, 0x82d8d5],
            &[0xff48b0, 0xffe800, 0x0075bf, 0x82d8d5, 0x042b2f],
        ),
        7 => (
            Technique::Weave,
            &[0xd9381e, 0xf2a81d, 0x1f3fa8, 0xf4b6c2, 0x4a0f1c],
            &[0xd9381e, 0xf2a81d, 0x3c62d8, 0xf4b6c2, 0x1d060a],
        ),
        8 => (
            Technique::Dabs,
            &[0xffd23f, 0xff9f45, 0xf2694b, 0xc58be0, 0x6a3a9e],
            &[0x241440, 0x5b3590, 0xb45fa8, 0xf07a5a, 0xffc24d],
        ),
        _ => return None,
    };
    Some((technique, if dark { night } else { light }.iter().map(|c| rgb(*c)).collect()))
}
