//! Where the brush goes. Each layer is finer than the one before and covers the whole picture, so a day
//! with two layers is as whole as one with eight.
use crate::scene::{cosine, mix, sine, Chance, Color, Scene, Technique};
use crate::SHAPE;

/// More would not show.
pub const LAYERS: u8 = 8;

/// Bristles of a brush.
pub(crate) const HAIRS: usize = 8;

pub(crate) struct Dab {
    pub x: f32,
    pub y: f32,
    /// The way it goes, as long as 1.
    pub along: (f32, f32),
    pub half_long: f32,
    pub half_wide: f32,
    pub hairs: [u32; HAIRS],
    /// How far each hair begins and ends before the others.
    pub ragged: [(f32, f32); HAIRS],
}

pub(crate) enum Mark {
    Dab(Dab),
    Block {
        x: f32,
        y: f32,
        side: f32,
        color: u32,
    },
    Dot {
        x: f32,
        y: f32,
        r: f32,
        color: Color,
        cover: f32,
    },
    /// A piece of a thread, from `x` on.
    Thread {
        x: f32,
        long: f32,
        y: (f32, f32),
        half: f32,
        color: u32,
    },
    Wash {
        x: f32,
        y: f32,
        wide: f32,
        high: f32,
        turn: f32,
        color: Color,
        cover: f32,
    },
}

pub struct Layer {
    pub(crate) marks: Vec<Mark>,
}

pub(crate) fn pack(c: Color) -> u32 {
    let b = |v: f32| (v + 0.5) as u32;
    b(c[0]) | b(c[1]) << 8 | b(c[2]) << 16 | 255 << 24
}

fn shade(c: Color, by: f32) -> Color {
    c.map(|v| (v + by).clamp(0.0, 255.0))
}

/// `start` made smaller by `by` for each layer.
fn finer(start: f32, by: f32, layer: u8) -> f32 {
    (0..layer).fold(start, |s, _| s * by)
}

impl Layer {
    /// The marks of layer `i`, for a picture that is this many pixels wide.
    pub fn new(scene: &Scene, width: u32, i: u8) -> Self {
        let w = width as f32;
        let h = w / SHAPE;
        // The sizes below are for a picture of 700 pixels.
        let unit = w / 700.0;
        let mut r = Chance::new(scene.seed ^ (u64::from(i) + 1).wrapping_mul(0x2545_f491_4f6c_dd1d));
        let marks = match scene.technique {
            Technique::Brush => brush(scene, w, h, unit, i, &mut r),
            Technique::Pixels => pixels(scene, w, h, unit, i, &mut r),
            Technique::Dots => dots(scene, w, h, unit, i),
            Technique::Threads => threads(scene, w, h, unit, i, &mut r),
            Technique::Wash => wash(scene, w, h, unit, i, &mut r),
        };
        Self { marks }
    }

    /// How many marks this part of the layer has, where 1 is all of it.
    pub fn part(&self, part: f32) -> usize {
        (self.marks.len() as f64 * f64::from(part.clamp(0.0, 1.0))) as usize
    }

    /// Lines on the bare canvas that show what the day's picture will be of.
    pub fn sketch(scene: &Scene, width: u32) -> Self {
        let w = width as f32;
        let h = w / SHAPE;
        let unit = w / 700.0;
        let color = pack(mix(scene.ground(), scene.paints[0], 0.45));
        let (half, step) = ((0.8 * unit).max(0.7), 4.0 * unit);
        let mut marks = vec![];
        let mut line =
            |x: f32, long: f32, y: (f32, f32)| marks.push(Mark::Thread { x, long, y, half, color });
        let mut x = 0.0;
        while x < w {
            let (now, next) = (scene.tops(x / w), scene.tops((x + step) / w));
            for i in 0..now.len() {
                // It stops where a hill in front of it begins.
                if now[i + 1..].iter().all(|front| *front > now[i]) {
                    line(x, step, (now[i] * h, next[i] * h));
                }
            }
            x += step;
        }
        let (x, y, r) = scene.light;
        for k in 0..40 {
            let a = |k: i32| k as f32 * std::f32::consts::TAU / 40.0;
            let at = |k: i32| (x * w + cosine(a(k)) * r * h, y * h + sine(a(k)) * r * h);
            let (p, q) = (at(k), at(k + 1));
            let (p, q) = if p.0 <= q.0 { (p, q) } else { (q, p) };
            if scene.tone(p.0 / w, p.1 / h + 0.02).is_none() || p.1 < y * h {
                line(p.0, (q.0 - p.0).max(half * 2.0), (p.1, q.1));
            }
        }
        Self { marks }
    }
}

fn brush(scene: &Scene, w: f32, h: f32, unit: f32, i: u8, r: &mut Chance) -> Vec<Mark> {
    let size = finer(74.0, 0.72, i) * unit;
    let many = (w * h / (size * size) * if i == 0 { 3.2 } else { 0.9 }) as usize;
    let dab = |_| {
        let (x, y) = (r.part() * w, r.part() * h);
        let (u, v) = (x / w, y / h);
        // Along what is there, not across it.
        let tone = |u, v| scene.tone(u, v).unwrap_or(0.8);
        let here = tone(u, v);
        let (gx, gy) = ((tone(u + 0.012, v) - here) * 1.0, tone(u, v + 0.03) - here);
        let (ax, ay) = (gy + 0.012 + r.side() * 0.02, -gx + r.side() * 0.02);
        let long = (ax * ax + ay * ay).sqrt().max(1e-6);
        let base = scene.color(u, v, r.side() * 0.065);
        let half_long = size * (0.5 + r.part() * 0.35);
        let mut hairs = [0; HAIRS];
        let mut ragged = [(0.0, 0.0); HAIRS];
        for (hair, rag) in hairs.iter_mut().zip(&mut ragged) {
            *hair = pack(shade(base, r.side() * 13.0));
            *rag = (r.part() * size * 0.16, r.part() * size * 0.3);
        }
        Mark::Dab(Dab {
            x,
            y,
            along: (ax / long, ay / long),
            half_long,
            half_wide: size * 0.34,
            hairs,
            ragged,
        })
    };
    (0..many).map(dab).collect()
}

fn pixels(scene: &Scene, w: f32, h: f32, unit: f32, i: u8, r: &mut Chance) -> Vec<Mark> {
    const MIX: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
    let side = [70.0, 46.0, 32.0, 22.0, 16.0, 12.0, 9.0, 7.0][usize::from(i.min(7))] * unit;
    let (across, down) = ((w / side).ceil() as usize, (h / side).ceil() as usize);
    let mut marks = Vec::with_capacity(across * down);
    for b in 0..down {
        for a in 0..across {
            // What is left of the layer before shows through.
            if i > 0 && r.part() < 0.38 {
                continue;
            }
            let (x, y) = (a as f32 * side, b as f32 * side);
            let off = (f32::from(MIX[b % 4 * 4 + a % 4]) / 16.0 - 0.47) * 0.34;
            let color = scene.color((x + side / 2.0) / w, (y + side / 2.0) / h, off);
            marks.push(Mark::Block { x, y, side, color: pack(scene.nearest(color)) });
        }
    }
    marks
}

fn dots(scene: &Scene, w: f32, h: f32, unit: f32, i: u8) -> Vec<Mark> {
    // One ink for each layer, and in the end the first ones again, finer.
    const INK: [usize; 8] = [3, 2, 1, 5, 0, 2, 1, 0];
    let ink = INK[usize::from(i % 8)];
    let space = finer(30.0, 0.85, i) * unit;
    let turn = 0.26 + f32::from(i) * 0.5;
    let (c, s) = (cosine(turn), sine(turn));
    let far = (w * w + h * h).sqrt() / 2.0;
    let n = (far / space) as i32 + 1;
    let mut marks = vec![];
    if i == 0 {
        // The paper is the lightest paint.
        marks.push(Mark::Block { x: 0.0, y: 0.0, side: w, color: pack(scene.paints[4]) });
    }
    for b in -n..=n {
        for a in -n..=n {
            let (a, b) = (a as f32 * space, b as f32 * space);
            let (x, y) = (w / 2.0 + a * c - b * s, h / 2.0 + a * s + b * c);
            if x < -space || y < -space || x > w + space || y > h + space {
                continue;
            }
            let tone = scene.tone(x / w, y / h);
            let much = match tone {
                None => {
                    if ink == 5 {
                        0.74
                    } else {
                        0.0
                    }
                }
                Some(_) if ink == 5 => 0.0,
                Some(t) => {
                    let m = (1.0 - (t * 4.0 - ink as f32).abs() * 0.62).max(0.0) * 0.68;
                    if i == 0 {
                        m.max(0.3)
                    } else {
                        m
                    }
                }
            };
            if much > 0.08 {
                marks.push(Mark::Dot { x, y, r: much * space, color: scene.paints[ink], cover: 0.86 });
            }
        }
    }
    marks
}

fn threads(scene: &Scene, w: f32, h: f32, unit: f32, i: u8, r: &mut Chance) -> Vec<Mark> {
    let gap = finer(26.0, 0.82, i) * unit;
    let long = 7.0 * unit;
    let mut marks = vec![];
    if i == 0 {
        marks.push(Mark::Block { x: 0.0, y: 0.0, side: w, color: pack(scene.paints[0]) });
    }
    let mut y = r.part() * gap;
    while y < h + gap {
        let v = y / h;
        let bend = |x: f32| y + sine(x / w * 7.0 + v * 8.0 + f32::from(i)) * gap * 0.5;
        let off = sine(y / unit + f32::from(i)) * 0.05;
        let mut x = 0.0;
        while x < w {
            let color = pack(scene.color(x / w, v, off));
            marks.push(Mark::Thread { x, long, y: (bend(x), bend(x + long)), half: gap * 0.27, color });
            x += long;
        }
        y += gap;
    }
    marks
}

fn wash(scene: &Scene, w: f32, h: f32, unit: f32, i: u8, r: &mut Chance) -> Vec<Mark> {
    let size = finer(150.0, 0.78, i) * unit;
    let many = (w * h / (size * size) * if i == 0 { 9.0 } else { 2.6 }) as usize;
    let mut marks = vec![];
    if i == 0 {
        marks.push(Mark::Block { x: 0.0, y: 0.0, side: w, color: pack(scene.paints[4]) });
    }
    marks.extend((0..many).map(|_| {
        let (x, y) = (r.part() * w, r.part() * h);
        let size = size * (0.6 + r.part() * 0.8);
        Mark::Wash {
            x,
            y,
            wide: size * 0.95,
            high: size * 0.42,
            turn: r.part() * 6.0,
            color: scene.color(x / w, y / h, 0.0),
            cover: 0.5,
        }
    }));
    marks
}
