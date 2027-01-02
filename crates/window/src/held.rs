//! Keeps the window quick while its size changes. A large picture takes longer to paint than one step of dragging
//! the window's edge may last, so the new size is painted beside the window's own work. Until that is ready, the
//! window shows the last one, stretched.
use crate::paint::Work;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The last picture of one place in the window.
pub struct Held<T> {
    state: Arc<Mutex<State<T>>>,
    make: Arc<dyn Fn(&Work) -> T + Send + Sync>,
    /// Called from another thread when there is a new picture to show.
    ready: Arc<dyn Fn() + Send + Sync>,
}

struct State<T> {
    shown: Option<(Work, T)>,
    /// What to paint next. Only the newest counts: a size that the window has left already is never painted.
    wanted: Option<Work>,
    busy: bool,
}

impl<T: Clone + Send + 'static> Held<T> {
    pub fn new(
        make: impl Fn(&Work) -> T + Send + Sync + 'static,
        ready: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let state = State { shown: None, wanted: None, busy: false };
        Self { state: Arc::new(Mutex::new(state)), make: Arc::new(make), ready: Arc::new(ready) }
    }

    /// The picture to show now. It has another size than asked for while the right one is being painted. The first
    /// one, and one in other colours, is painted at once: there is nothing to show in its place.
    pub fn picture(&self, work: Work) -> T {
        let mut state = lock(&self.state);
        if let Some((shown, picture)) = &state.shown {
            let picture = picture.clone();
            if *shown == work {
                state.wanted = None;
                return picture;
            }
            if alike(shown, &work) {
                state.wanted = Some(work);
                if !state.busy {
                    state.busy = true;
                    drop(state);
                    self.paint_beside();
                }
                return picture;
            }
        }
        let picture = (self.make)(&work);
        state.shown = Some((work, picture.clone()));
        state.wanted = None;
        picture
    }

    fn paint_beside(&self) {
        let (state, make, ready) = (self.state.clone(), self.make.clone(), self.ready.clone());
        std::thread::spawn(move || loop {
            let work = {
                let mut state = lock(&state);
                let Some(work) = state.wanted.clone() else {
                    state.busy = false;
                    return;
                };
                work
            };
            let picture = make(&work);
            let mut now = lock(&state);
            // The window went back to the size that it shows.
            if now.wanted.is_none() {
                continue;
            }
            if now.wanted.as_ref() == Some(&work) {
                now.wanted = None;
            }
            // The colours can have changed since.
            if now.shown.as_ref().is_some_and(|(shown, _)| alike(shown, &work) && *shown != work) {
                now.shown = Some((work, picture));
                drop(now);
                ready();
            }
        });
    }
}

fn lock<T>(state: &Mutex<State<T>>) -> MutexGuard<'_, State<T>> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The same picture, in any size.
fn alike(a: &Work, b: &Work) -> bool {
    *a == Work { width: a.width, height: a.height, ..b.clone() }
}
