//! Puts marks on a canvas.
use crate::marks::{pack, Dab, Layer, Mark, HAIRS};
use crate::scene::{sine, Chance, Color, Scene};
use crate::SHAPE;
use std::ops::Range;

/// Red, green, blue and how solid it is.
pub type Pixel = [u8; 4];

#[derive(Clone)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Pixel>,
}

/// From here on it is worth it to paint with more than one thread.
const LARGE: usize = 300_000;

/// Some rows of a canvas.
struct Band<'a> {
    width: usize,
    top: i32,
    pixels: &'a mut [Pixel],
}

impl Canvas {
    pub(crate) fn new(width: u32, ground: Color) -> Self {
        let width = width.max(1);
        let height = ((width as f32 / SHAPE) as u32).max(1);
        let pixels = vec![pack(ground).to_le_bytes(); width as usize * height as usize];
        Self { width, height, pixels }
    }

    /// Paints some of the marks of a layer, in the order in which they come.
    pub fn add(&mut self, layer: &Layer, which: Range<usize>) {
        let end = which.end.min(layer.marks.len());
        let Some(marks) = layer.marks.get(which.start..end).filter(|m| !m.is_empty()) else { return };
        let width = self.width as usize;
        let work = self.pixels.len() * marks.len() / layer.marks.len();
        let threads = match std::thread::available_parallelism() {
            Ok(n) if work >= LARGE => n.get().min(8),
            _ => 1,
        };
        let rows = (self.height as usize).div_ceil(threads);
        let bands = self.pixels.chunks_mut(rows * width).enumerate();
        let bands = bands.map(|(i, pixels)| Band { width, top: (i * rows) as i32, pixels });
        let paint = |mut b: Band| marks.iter().for_each(|m| b.mark(m));
        if threads == 1 {
            bands.for_each(paint);
        } else {
            std::thread::scope(|s| bands.for_each(|b| drop(s.spawn(move || paint(b)))));
        }
    }

    /// Half as large.
    pub(crate) fn halved(&self) -> Self {
        let (w, h) = (self.width as usize / 2, self.height as usize / 2);
        let mut pixels = Vec::with_capacity(w * h);
        for rows in self.pixels.chunks_exact(self.width as usize * 2).take(h) {
            let (a, b) = rows.split_at(self.width as usize);
            for (a, b) in a.as_chunks::<2>().0.iter().zip(b.as_chunks::<2>().0).take(w) {
                let sum = |i: usize| {
                    u16::from(a[0][i]) + u16::from(a[1][i]) + u16::from(b[0][i]) + u16::from(b[1][i])
                };
                pixels.push([0, 1, 2, 3].map(|i| ((sum(i) + 2) / 4) as u8));
            }
        }
        Self { width: w as u32, height: h as u32, pixels }
    }

    /// One stroke of a dry brush in the paints of the day, on nothing.
    pub fn stroke(scene: &Scene, width: u32, height: u32) -> Self {
        let (w, h) = (width.max(1) as usize, height.max(1) as usize);
        let mut pixels = vec![[0; 4]; w * h];
        let mut r = Chance::new(scene.seed ^ 0x51);
        let hairs = (h / 2).clamp(1, 40);
        let space = h as f32 * 0.75 / hairs as f32;
        let thick = space * 2.4;
        for k in 0..hairs {
            let color = scene.paints[[1, 2, 3, 5][(r.next() % 4) as usize]];
            let from = r.part() * 0.03;
            let to = 1.0 - r.part() * r.part() * 0.35;
            let dry = 0.35 + r.part() * 0.5;
            let (shift, y0) = (r.part() * 6.0, h as f32 * 0.1 + k as f32 * space);
            for x in (from * w as f32) as usize..(to * w as f32) as usize {
                let t = x as f32 / w as f32;
                // The paint runs out towards the end.
                let much = (1.15 - t / to * dry + sine(t * 60.0 + shift) * 0.12 * t).clamp(0.0, 1.0);
                let y = y0 + sine(t * 3.0 + 0.4) * h as f32 * 0.07;
                for (row, cover) in covered(y, y + thick, h) {
                    let a = (cover * much * 210.0) as u8;
                    let p = &mut pixels[row * w + x];
                    if a > p[3] {
                        *p = [color[0] as u8, color[1] as u8, color[2] as u8, a];
                    }
                }
            }
        }
        Self { width: w as u32, height: h as u32, pixels }
    }
}

/// The pixels from `a` to `b`, and how much of each.
fn covered(a: f32, b: f32, most: usize) -> impl Iterator<Item = (usize, f32)> {
    let (a, b) = (a.max(0.0), b.min(most as f32));
    (a as usize..(b.max(0.0).ceil() as usize)).map(move |i| {
        let i0 = i as f32;
        (i, ((i0 + 1.0).min(b) - i0.max(a)).max(0.0))
    })
}

/// `cover` goes from 0 to 256. Sixteen bits are enough for every step, which is what makes it quick.
#[inline(always)]
fn blend(p: &mut Pixel, c: [u16; 4], cover: u16) {
    for (p, c) in p.iter_mut().zip(c) {
        *p = ((u16::from(*p) * (256 - cover) + c * cover) >> 8) as u8;
    }
}

/// The same for pixels next to each other. Written for eight at a time, so that the compiler uses the wide
/// instructions that every processor has.
fn blend_all(row: &mut [Pixel], c: [u16; 4], cover: u16) {
    if cover >= 256 {
        return row.fill(c.map(|v| v as u8));
    }
    let (rest, add) = (256 - cover, c.map(|v| v * cover));
    let (eights, others) = row.as_flattened_mut().as_chunks_mut::<32>();
    for e in eights {
        for (i, p) in e.iter_mut().enumerate() {
            *p = ((u16::from(*p) * rest + add[i % 4]) >> 8) as u8;
        }
    }
    for (i, p) in others.iter_mut().enumerate() {
        *p = ((u16::from(*p) * rest + add[i % 4]) >> 8) as u8;
    }
}

/// Pixels that are each covered differently, for which `cover` says how much from 0 to 1, eight at a time.
/// `first` is where the first of them is.
#[inline(always)]
fn edge(row: &mut [Pixel], first: usize, c: [u16; 4], cover: impl Fn([f32; 8]) -> [f32; 8]) {
    const STEPS: [f32; 8] = [0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5];
    for (n, e) in row.chunks_mut(8).enumerate() {
        let at = (first + n * 8) as f32;
        let covers = cover(STEPS.map(|s| at + s));
        // The last bits of this sum are the whole number, which is quicker than asking for it.
        let covers = covers.map(|v| ((v * 256.0 + 8_388_608.0).to_bits() & 511) as u16);
        if let Ok(e) = <&mut [Pixel; 8]>::try_from(&mut *e) {
            for (p, much) in e.iter_mut().zip(covers) {
                blend(p, c, much);
            }
        } else {
            e.iter_mut().zip(covers).for_each(|(p, much)| blend(p, c, much));
        }
    }
}

/// Two edges, from `out.0` to `inner.0` and from `inner.1` to `out.1`, and a middle that is covered by `full` all
/// over.
#[inline(always)]
fn soft(
    row: &mut [Pixel],
    out: (f32, f32),
    inner: (f32, f32),
    c: [u16; 4],
    full: f32,
    cover: impl Fn([f32; 8]) -> [f32; 8],
) {
    let (a, d) = span(out.0, out.1, row.len());
    let d = d.max(a);
    let (b, e) = if inner.1 - inner.0 < 2.0 { (d, d) } else { span(inner.0 + 1.0, inner.1, row.len()) };
    let b = b.clamp(a, d);
    let e = e.clamp(b, d);
    edge(&mut row[a..b], a, c, &cover);
    edge(&mut row[e..d], e, c, &cover);
    blend_all(&mut row[b..e], c, (full * 256.0) as u16);
}

fn whole(c: Color) -> [u16; 4] {
    [c[0] as u16, c[1] as u16, c[2] as u16, 255]
}

impl Band<'_> {
    /// The rows from `a` to `b` that are in this band, and for each how far down the picture it is.
    fn rows(&mut self, a: f32, b: f32) -> impl Iterator<Item = (f32, &mut [Pixel])> {
        let high = (self.pixels.len() / self.width) as i32;
        let first = (a.floor() as i32 - self.top).clamp(0, high) as usize;
        let last = (b.ceil() as i32 - self.top).clamp(first as i32, high) as usize;
        let top = self.top;
        let rows = self.pixels[first * self.width..last * self.width].chunks_exact_mut(self.width);
        rows.enumerate().map(move |(i, row)| ((i + first) as f32 + top as f32 + 0.5, row))
    }

    fn mark(&mut self, m: &Mark) {
        match m {
            Mark::Dab(d) => self.dab(d),
            Mark::Block { x, y, side, color } => {
                let (from, to) = span(*x, x + side, self.width);
                for (_, row) in self.rows(y.floor(), (y + side).floor()) {
                    row[from..to].fill(color.to_le_bytes());
                }
            }
            Mark::Dot { x, y, r, color, cover } => self.dot(*x, *y, *r, *color, *cover),
            Mark::Thread { x, long, y, half, color } => self.thread(*x, *long, *y, *half, *color),
            Mark::Wash { x, y, wide, high, turn, color, cover } => {
                self.wash((*x, *y), (*wide, *high), *turn, *color, *cover);
            }
        }
    }

    fn dab(&mut self, d: &Dab) {
        let (c, s) = d.along;
        let (long, wide) = (d.half_long, d.half_wide);
        let reach = (s * long).abs() + (c * wide).abs();
        let width = self.width;
        let hair = HAIRS as f32 / (2.0 * wide);
        let step = (fixed(c), fixed(-s * hair));
        let hairs = d.hairs.map(u32::to_le_bytes);
        let ends = d.ragged.map(|(begin, end)| (fixed(begin - long), fixed(long - end)));
        for (y, row) in self.rows(d.y - reach, d.y + reach) {
            let dy = y - d.y;
            // Where this row goes in and out of the dab, along it and across it.
            let (mut from, mut to) = (f32::MIN, f32::MAX);
            for (slope, at, half) in [(c, dy * s, long), (-s, dy * c, wide)] {
                if slope.abs() > 1e-4 {
                    let (p, q) = ((-half - at) / slope, (half - at) / slope);
                    from = from.max(p.min(q));
                    to = to.min(p.max(q));
                } else if at.abs() > half {
                    to = f32::MIN;
                }
            }
            if to <= from {
                continue;
            }
            let (from, to) = span(d.x + from, d.x + to, width);
            let dx = from as f32 + 0.5 - d.x;
            // Whole numbers from here, with 16 bits behind the point, because this is most of the work.
            let (mut a, mut b) = (fixed(dx * c + dy * s), fixed((-dx * s + dy * c + wide) * hair));
            for p in &mut row[from.min(to)..to] {
                let k = (b >> 16) as usize % HAIRS;
                if a >= ends[k].0 && a <= ends[k].1 {
                    *p = hairs[k];
                }
                a = a.wrapping_add(step.0);
                b = b.wrapping_add(step.1);
            }
        }
    }

    fn dot(&mut self, x: f32, y: f32, r: f32, color: Color, cover: f32) {
        let color = whole(color);
        let (outer, inner) = (r + 0.5, r - 0.5);
        for (at, row) in self.rows(y - outer, y + outer) {
            let dy = (at - y) * (at - y);
            let half = (outer * outer - dy).max(0.0).sqrt();
            let full = (inner.max(0.0) * inner - dy).max(0.0).sqrt();
            soft(row, (x - half, x + half), (x - full, x + full), color, cover, |at| {
                at.map(|at| (outer - ((at - x) * (at - x) + dy).sqrt()).clamp(0.0, 1.0) * cover)
            });
        }
    }

    fn thread(&mut self, x: f32, long: f32, y: (f32, f32), half: f32, color: u32) {
        let (from, to) = span(x, x + long, self.width);
        let slope = (y.1 - y.0) / long;
        let c = color.to_le_bytes().map(u16::from);
        let (high, low) = (y.0.min(y.1), y.0.max(y.1));
        for (at, row) in self.rows(high - half - 1.0, low + half + 1.0) {
            let row = &mut row[from.min(to)..to];
            if at > low - half + 0.5 && at < high + half - 0.5 {
                row.fill(color.to_le_bytes());
                continue;
            }
            for (i, p) in row.iter_mut().enumerate() {
                let middle = y.0 + ((from + i) as f32 + 0.5 - x) * slope;
                let edge = (half + 0.5 - (at - middle).abs()).clamp(0.0, 1.0);
                blend(p, c, (edge * 256.0) as u16);
            }
        }
    }

    fn wash(&mut self, at: (f32, f32), size: (f32, f32), turn: f32, color: Color, cover: f32) {
        // How much of the way in from the edge the paint gets thicker.
        const SOFT: f32 = 0.4;
        let color = whole(color);
        let (x, y) = at;
        let (wide, high) = (1.0 / size.0, 1.0 / size.1);
        let thicker = cover / SOFT;
        for (row_at, row) in self.rows(y - size.1, y + size.1) {
            let dy = (row_at - y) * high;
            let left = (1.0 - dy * dy).max(0.0);
            // The edge comes and goes a bit from row to row.
            let uneven = 1.0 / (1.0 + 0.16 * sine(dy * 5.0 + turn) * left);
            let middle = x + sine(dy * 3.0 + turn * 2.0) * size.0 * 0.12;
            let scale = wide * uneven;
            let (half, full) = (left.sqrt() / scale, (left - SOFT).max(0.0).sqrt() / scale);
            soft(row, (middle - half, middle + half), (middle - full, middle + full), color, cover, |at| {
                at.map(|at| (left - (at - middle) * (at - middle) * scale * scale).clamp(0.0, SOFT) * thicker)
            });
        }
    }
}

fn fixed(v: f32) -> i32 {
    (v * 65536.0) as i32
}

/// The pixels from `a` to `b` that a row of this width has.
fn span(a: f32, b: f32, width: usize) -> (usize, usize) {
    let most = width as f32;
    (a.clamp(0.0, most) as usize, b.clamp(0.0, most) as usize)
}
