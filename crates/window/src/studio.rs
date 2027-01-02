//! Paints the pictures for the places in the window where they are shown.
use crate::ui::{Art, Hung, Main};
use proven_link::{today, Picture};
use proven_paint::{picture, Canvas, Layer, Scene, LAYERS, SHAPE};
use proven_window::pictures::date;
use slint::{
    ComponentHandle, Image, Model, ModelRc, ModelTracker, Rgba8Pixel, SharedPixelBuffer, Timer, VecModel,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long a new layer takes to appear, and the time between two steps of it.
const DRIES: Duration = Duration::from_millis(900);
const STEP: Duration = Duration::from_millis(16);
/// Pictures next to each other.
const ROW: usize = 3;

pub const LARGE: usize = 0;
const SMALL: usize = 1;
const CHOSEN: usize = 2;

fn scene(p: Picture) -> Scene {
    Scene::new(u64::from(p.seed), p.day.day)
}

fn image(c: &Canvas) -> Image {
    let bytes = c.pixels.as_flattened();
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(bytes, c.width, c.height))
}

/// A picture as it is on the screen now.
struct Shown {
    of: Picture,
    canvas: Canvas,
}

/// A layer that is being painted.
struct Wet {
    layer: Layer,
    done: usize,
    began: Instant,
}

#[derive(Default)]
struct Place {
    /// In pixels of the screen. 0 until the window has such a place.
    wide: Cell<u32>,
    shown: RefCell<Option<Shown>>,
    wet: RefCell<Option<Wet>>,
}

impl Place {
    /// Makes this place show `p`. A layer that is new since the last time is painted while the person looks.
    fn show(&self, p: Picture) -> Option<Image> {
        let wide = self.wide.get();
        if wide == 0 {
            return None;
        }
        let mut shown = self.shown.borrow_mut();
        if let Some(s) = shown
            .as_ref()
            .filter(|s| s.canvas.width == wide && (s.of.seed, s.of.day.day) == (p.seed, p.day.day))
        {
            if s.of.day.layers == p.day.layers {
                return None;
            }
            let new = p.day.layers.min(LAYERS);
            if new > s.of.day.layers {
                let scene = scene(p);
                // The ones before the last, if more than one is new.
                let canvas = picture(&scene, wide, new - 1);
                let layer = Layer::new(&scene, canvas.width, new - 1);
                let now = image(&canvas);
                *shown = Some(Shown { of: p, canvas });
                *self.wet.borrow_mut() = Some(Wet { layer, done: 0, began: Instant::now() });
                return Some(now);
            }
        }
        self.wet.take();
        let canvas = picture(&scene(p), wide, p.day.layers);
        let now = image(&canvas);
        *shown = Some(Shown { of: p, canvas });
        Some(now)
    }

    /// Goes on with the new layer.
    fn paint(&self) -> Option<Image> {
        let mut wet = self.wet.borrow_mut();
        let w = wet.as_mut()?;
        let mut shown = self.shown.borrow_mut();
        let s = shown.as_mut()?;
        let part = w.began.elapsed().as_secs_f32() / DRIES.as_secs_f32();
        if part >= 1.0 {
            wet.take();
            // Small ones are painted in another way when they are whole.
            s.canvas = picture(&scene(s.of), s.canvas.width, s.of.day.layers);
        } else {
            let to = w.layer.part(part);
            s.canvas.add(&w.layer, w.done..to);
            w.done = to;
        }
        Some(image(&s.canvas))
    }
}

/// The rows of the page with all pictures. Only those on the screen are asked for, and painted.
struct Wall {
    all: Vec<Picture>,
    wide: u32,
}

impl Model for Wall {
    type Data = ModelRc<Hung>;
    fn row_count(&self) -> usize {
        self.all.len().div_ceil(ROW)
    }
    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let hung = self.all.chunks(ROW).nth(row)?.iter().map(|p| Hung {
            image: image(&picture(&scene(*p), self.wide, p.day.layers)),
            day: p.day.day,
            name: date(p.day.day).into(),
        });
        Some(ModelRc::new(VecModel::from(hung.collect::<Vec<_>>())))
    }
    fn model_tracker(&self) -> &dyn ModelTracker {
        &()
    }
}

#[derive(Default)]
pub struct Studio {
    places: [Place; 3],
    /// What the window should show.
    now: Cell<Option<Picture>>,
    all: RefCell<Vec<Picture>>,
    /// The one that the person wants to see large. The newest one if nothing.
    chosen: Cell<Option<i32>>,
    /// What the stroke and the wall were made for.
    stroke_of: Cell<Option<(u32, i32)>>,
    hung: RefCell<(Vec<Picture>, u32)>,
    brush: Timer,
    settle: Timer,
}

impl Studio {
    /// Shows these. Costs nothing if they are on the screen already.
    pub fn show(self: &Rc<Self>, w: &Main, now: Option<Picture>, all: Vec<Picture>, hanging: bool) {
        self.now.set(now);
        self.all.replace(all);
        let art = w.global::<Art>();
        art.set_on(now.is_some());
        let Some(now) = now else { return };
        if self.stroke_of.replace(Some((now.seed, now.day.day))) != Some((now.seed, now.day.day)) {
            art.set_stroke(image(&Canvas::stroke(&scene(now), 1480, 36)));
        }
        art.set_begun(now.day.layers > 0);
        art.set_about(if now.day.layers == 0 {
            "Pictures, nothing painted today".into()
        } else {
            "Pictures, today's is being painted".into()
        });
        self.fill(w, hanging);
    }

    fn fill(self: &Rc<Self>, w: &Main, hanging: bool) {
        let Some(now) = self.now.get() else { return };
        let art = w.global::<Art>();
        if let Some(i) = self.places[LARGE].show(now) {
            art.set_large(i);
        }
        if let Some(i) = self.places[SMALL].show(now) {
            art.set_small(i);
        }
        let all = self.all.borrow();
        if let Some(first) = all.first().filter(|_| hanging) {
            let chosen = all.iter().find(|p| Some(p.day.day) == self.chosen.get()).unwrap_or(first);
            if let Some(i) = self.places[CHOSEN].show(*chosen) {
                art.set_chosen(i);
            }
            art.set_chosen_name(date(chosen.day.day).into());
            art.set_chosen_day(chosen.day.day);
            art.set_none_yet(all.iter().all(|p| p.day.layers == 0));
            // As wide as the large one without the two gaps.
            let wide = self.places[CHOSEN].wide.get();
            let wide = (wide.saturating_sub((28.0 * w.window().scale_factor()) as u32) / ROW as u32).max(1);
            let mut hung = self.hung.borrow_mut();
            if *hung != (all.clone(), wide) {
                *hung = (all.clone(), wide);
                art.set_days(ModelRc::new(Wall { all: all.clone(), wide }));
            }
        }
        drop(all);
        if self.places.iter().any(|p| p.wet.borrow().is_some()) && !self.brush.running() {
            let (me, w) = (Rc::downgrade(self), w.as_weak());
            self.brush.start(slint::TimerMode::Repeated, STEP, move || {
                if let (Some(me), Some(w)) = (me.upgrade(), w.upgrade()) {
                    me.step(&w);
                }
            });
        }
    }

    fn step(&self, w: &Main) {
        let art = w.global::<Art>();
        let set = [Art::set_large, Art::set_small, Art::set_chosen];
        for (place, set) in self.places.iter().zip(set) {
            if let Some(i) = place.paint() {
                set(&art, i);
            }
        }
        if self.places.iter().all(|p| p.wet.borrow().is_none()) {
            self.brush.stop();
        }
    }

    /// A place in the window has this size now. Until it has been painted for it, the picture that was there
    /// is stretched.
    pub fn sized(self: &Rc<Self>, w: &Main, which: usize, wide: f32, high: f32) {
        let Some(place) = self.places.get(which).filter(|_| wide >= 1.0 && high >= 1.0) else { return };
        // It covers the place, and what does not fit is left out.
        let wide = (wide.max(high * SHAPE) * w.window().scale_factor()).ceil() as u32;
        let first = place.wide.replace(wide) == 0;
        let (me, w) = (Rc::downgrade(self), w.as_weak());
        let wait = if first { Duration::ZERO } else { Duration::from_millis(80) };
        self.settle.start(slint::TimerMode::SingleShot, wait, move || {
            if let (Some(me), Some(w)) = (me.upgrade(), w.upgrade()) {
                me.fill(&w, w.get_page() == "pictures");
            }
        });
    }

    pub fn choose(&self, day: i32) {
        // Today stays chosen when it becomes another day.
        self.chosen.set((day != today()).then_some(day));
    }
}
