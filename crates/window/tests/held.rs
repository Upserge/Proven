#![allow(clippy::unwrap_used)]
use proven_window::{held::Held, paint::*};
use std::sync::{mpsc::*, Mutex};
use std::time::Duration;

fn work(width: usize, paper: f32) -> Work {
    let (technique, paints) = paints(8, false).unwrap();
    Work {
        technique,
        motif: Motif::Scene,
        width,
        height: 10,
        scale: 1.0,
        paints,
        paper: [paper; 3],
        dark: false,
    }
}

/// A picture is its width and its paper. One that is painted beside the window waits for "go".
fn held() -> (Held<(usize, f32)>, Sender<()>, Receiver<()>) {
    let (go, wait) = channel();
    let (tell, ready) = channel();
    let (wait, window) = (Mutex::new(wait), std::thread::current().id());
    let held = Held::new(
        move |w: &Work| {
            if std::thread::current().id() != window {
                wait.lock().unwrap().recv().unwrap();
            }
            (w.width, w.paper[0])
        },
        move || tell.send(()).unwrap(),
    );
    (held, go, ready)
}

const SOON: Duration = Duration::from_secs(10);

#[test]
fn a_new_size_never_holds_up_the_window() {
    let (held, go, ready) = held();
    assert_eq!(held.picture(work(100, 1.0)), (100, 1.0));
    // None of these wait, and they show what there is.
    for width in 101..200 {
        assert_eq!(held.picture(work(width, 1.0)), (100, 1.0));
    }
    // The newest size is there after at most one other: the one that was begun first.
    go.send(()).unwrap();
    go.send(()).unwrap();
    ready.recv_timeout(SOON).unwrap();
    if held.picture(work(199, 1.0)) != (199, 1.0) {
        ready.recv_timeout(SOON).unwrap();
        assert_eq!(held.picture(work(199, 1.0)), (199, 1.0));
    }
}

#[test]
fn other_colours_are_there_at_once_and_stay() {
    let (held, go, ready) = held();
    held.picture(work(100, 1.0));
    held.picture(work(120, 1.0));
    assert_eq!(held.picture(work(120, 2.0)), (120, 2.0));
    // What was begun in the old colours never comes back.
    go.send(()).unwrap();
    assert!(ready.recv_timeout(Duration::from_millis(200)).is_err());
    assert_eq!(held.picture(work(120, 2.0)), (120, 2.0));
}

#[test]
fn a_size_that_was_left_again_does_not_come_back() {
    let (held, go, ready) = held();
    held.picture(work(100, 1.0));
    held.picture(work(120, 1.0));
    assert_eq!(held.picture(work(100, 1.0)), (100, 1.0));
    go.send(()).unwrap();
    assert!(ready.recv_timeout(Duration::from_millis(200)).is_err());
    assert_eq!(held.picture(work(100, 1.0)), (100, 1.0));
}
