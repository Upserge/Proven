//! What there is to paint on a day: a light in the sky above some hills, and which paints and technique.

/// Numbers that look random and are always the same for the same seed.
pub(crate) struct Chance(u64);

impl Chance {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From 0 up to 1.
    pub fn part(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }

    /// From -1 up to 1.
    pub fn side(&mut self) -> f32 {
        self.part() * 2.0 - 1.0
    }
}

/// A sine close enough for a picture, made of steps that every processor does in the same way.
pub(crate) fn sine(x: f32) -> f32 {
    let turns = x * (1.0 / std::f32::consts::TAU);
    let t = turns - turns.floor() - 0.5;
    let y = t * (1.0 - t.abs() * 2.0) * 8.0;
    -(y * (0.775 + 0.225 * y.abs()))
}

pub(crate) fn cosine(x: f32) -> f32 {
    sine(x + std::f32::consts::FRAC_PI_2)
}

pub(crate) type Color = [f32; 3];

const fn rgb(c: u32) -> Color {
    [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32]
}

/// Five paints from dark to light, and one for the light in the sky.
type Palette = [Color; 6];

const PALETTES: [Palette; 8] = [
    // The colors of the painted looks: Afternoon, Night print, Overprint and Loom.
    [rgb(0x35184d), rgb(0x6a3a9e), rgb(0xf2694b), rgb(0xff9f45), rgb(0xffd23f), rgb(0xc58be0)],
    [rgb(0x05132a), rgb(0x0c2f5e), rgb(0x4f86c6), rgb(0x9cc3e8), rgb(0xf6e3da), rgb(0xee6f45)],
    [rgb(0x241a5c), rgb(0x0075bf), rgb(0xff48b0), rgb(0x82d8d5), rgb(0xffe800), rgb(0xffffff)],
    [rgb(0x4a0f1c), rgb(0xd9381e), rgb(0xf2a81d), rgb(0xf4b6c2), rgb(0xfdeae4), rgb(0x1f3fa8)],
    [rgb(0x16233f), rgb(0x1f5a7a), rgb(0x4aa39a), rgb(0xf0c987), rgb(0xf6ead2), rgb(0xe4572e)],
    [rgb(0x12312b), rgb(0x2f6b3f), rgb(0x8fa63a), rgb(0xe6cf5c), rgb(0xf7f0d0), rgb(0xd1495b)],
    [rgb(0x1d1a4b), rgb(0x4b3fa8), rgb(0x8d7be0), rgb(0xf2a7c3), rgb(0xfbe7ea), rgb(0xffc53d)],
    [rgb(0x40210f), rgb(0xa2431c), rgb(0xe08a2e), rgb(0xf4cf7c), rgb(0xfbf1da), rgb(0x1f6f8b)],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Technique {
    /// Dabs of a flat brush.
    Brush,
    /// Square pixels that mix few paints.
    Pixels,
    /// Dots of ink, as in a print.
    Dots,
    /// Threads from side to side.
    Threads,
    /// Thin paint with soft edges.
    Wash,
}

const TECHNIQUES: [Technique; 5] =
    [Technique::Brush, Technique::Pixels, Technique::Dots, Technique::Threads, Technique::Wash];

/// How many places there are in `Scene::tops`.
const PLACES: usize = 2048;

struct Hill {
    at: f32,
    rise: f32,
    wide: f32,
    shift: f32,
}

impl Hill {
    /// How far down its top is.
    fn top(&self, u: f32) -> f32 {
        let x = u * self.wide + self.shift;
        self.at + (sine(x) + 0.3 * sine(x * 3.1 + 1.0)) * self.rise
    }
}

pub struct Scene {
    pub(crate) seed: u64,
    pub technique: Technique,
    pub(crate) paints: Palette,
    /// How far down each hill begins, for places from left to right. Every mark asks for it.
    tops: Vec<[f32; 3]>,
    pub(crate) light: (f32, f32, f32),
    horizon: f32,
    drift: f32,
}

/// Which of `n` comes on this day. Every one comes once before any comes again, and never twice in a row.
fn turn(seed: u64, day: i64, n: usize, salt: u64) -> usize {
    let order = |block: i64| {
        let mut all: Vec<usize> = (0..n).collect();
        let mut r = Chance::new(seed ^ salt ^ (block as u64).wrapping_mul(0xd134_2543_de82_ef95));
        for i in (1..n).rev() {
            all.swap(i, (r.next() % (i as u64 + 1)) as usize);
        }
        all
    };
    let (block, at) = (day.div_euclid(n as i64), day.rem_euclid(n as i64) as usize);
    let mut all = order(block);
    if all.first() == order(block - 1).last() {
        all.swap(0, 1);
    }
    all[at]
}

impl Scene {
    /// `seed` belongs to the person's own copy of the app, so that two people have different pictures.
    pub fn new(seed: u64, day: i32) -> Self {
        let day = i64::from(day);
        let mut r = Chance::new(seed ^ (day as u64).wrapping_mul(0xa076_1d64_78bd_642f));
        let horizon = 0.45 + r.part() * 0.2;
        let light = (0.15 + r.part() * 0.7, horizon - 0.1 - r.part() * 0.2, 0.1 + r.part() * 0.09);
        let mut hill = |i: f32| Hill {
            at: horizon + i * 0.15,
            rise: 0.05 + r.part() * 0.08,
            wide: 3.0 + r.part() * 6.0,
            shift: r.part() * 9.0,
        };
        let hills = [hill(0.0), hill(1.0), hill(2.0)];
        let tops = (0..=PLACES).map(|x| hills.each_ref().map(|h| h.top(x as f32 / PLACES as f32))).collect();
        Self {
            seed: r.next(),
            technique: TECHNIQUES[turn(seed, day, TECHNIQUES.len(), 1)],
            paints: PALETTES[turn(seed, day, PALETTES.len(), 2)],
            tops,
            light,
            horizon,
            drift: r.part() * 6.0,
        }
    }

    /// How far down each hill begins here, the one at the back first.
    pub(crate) fn tops(&self, u: f32) -> [f32; 3] {
        self.tops[((u * PLACES as f32).max(0.0) as usize).min(PLACES)]
    }

    /// How light it is here, from 0 to 1, or `None` in the light itself.
    pub(crate) fn tone(&self, u: f32, v: f32) -> Option<f32> {
        for (i, top) in self.tops(u).into_iter().enumerate().rev() {
            if v > top {
                // Hills get darker towards the front.
                return Some((0.62 - i as f32 * 0.24 + (v - top) * 0.3).clamp(0.0, 1.0));
            }
        }
        let (x, y, r) = self.light;
        let (dx, dy) = ((u - x) * super::SHAPE, v - y);
        let far = (dx * dx + dy * dy).sqrt();
        if far < r {
            return None;
        }
        let sky = 0.95 - (self.horizon - v).max(0.0) * 0.8 + sine(u * 9.0 + v * 9.0 + self.drift) * 0.05;
        Some((sky + (0.35 - far).max(0.0) * 0.5).clamp(0.0, 1.0))
    }

    /// The paint for a place, a bit lighter or darker by `off`.
    pub(crate) fn color(&self, u: f32, v: f32, off: f32) -> Color {
        let Some(tone) = self.tone(u, v) else { return self.paints[5] };
        let t = ((tone + off) * 4.0).clamp(0.0, 3.999);
        let (i, f) = (t as usize, t - t.floor());
        mix(self.paints[i], self.paints[i + 1], f)
    }

    /// The one paint that is nearest to a colour.
    pub(crate) fn nearest(&self, c: Color) -> Color {
        let far = |p: &Color| p.iter().zip(c).map(|(a, b)| (a - b) * (a - b)).sum::<f32>();
        let mut best = self.paints[0];
        for p in &self.paints[1..] {
            if far(p) < far(&best) {
                best = *p;
            }
        }
        best
    }

    /// What is under the first layer: a canvas in a middle tone, as painters prepare one.
    pub(crate) fn ground(&self) -> Color {
        mix(mix(self.paints[2], self.paints[3], 0.5), [150.0, 140.0, 130.0], 0.45)
    }
}

pub(crate) fn mix(a: Color, b: Color, f: f32) -> Color {
    [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f]
}
