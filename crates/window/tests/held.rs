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

/// Its width and its paper.
type Picture = (usize, f32);

/// A picture that is painted beside the window says "begun", and waits for "go".
fn held() -> (Held<Picture>, Receiver<()>, Sender<()>, Receiver<()>) {
    let (begin, begun) = channel();
    let (go, wait) = channel();
    let (tell, ready) = channel();
    let (wait, window) = (Mutex::new(wait), std::thread::current().id());
    let held = Held::new(
        move |w: &Work| {
            if std::thread::current().id() != window {
                begin.send(()).unwrap();
                wait.lock().unwrap().recv().unwrap();
            }
            (w.width, w.paper[0])
        },
        move || tell.send(()).unwrap(),
    );
    (held, begun, go, ready)
}

const SOON: Duration = Duration::from_secs(10);

#[test]
fn a_new_size_never_holds_up_the_window() {
    let (held, begun, go, ready) = held();
    assert_eq!(held.picture(work(100, 1.0)), (100, 1.0));
    // None of these wait, and they show what there is.
    for width in 101..200 {
        assert_eq!(held.picture(work(width, 1.0)), (100, 1.0));
    }
    begun.recv_timeout(SOON).unwrap();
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
    let (held, begun, go, ready) = held();
    held.picture(work(100, 1.0));
    held.picture(work(120, 1.0));
    begun.recv_timeout(SOON).unwrap();
    assert_eq!(held.picture(work(120, 2.0)), (120, 2.0));
    // What was begun in the old colours never comes back.
    go.send(()).unwrap();
    assert!(ready.recv_timeout(Duration::from_millis(200)).is_err());
    assert_eq!(held.picture(work(120, 2.0)), (120, 2.0));
}

#[test]
fn a_size_that_was_left_again_does_not_come_back() {
    let (held, begun, go, ready) = held();
    held.picture(work(100, 1.0));
    held.picture(work(120, 1.0));
    begun.recv_timeout(SOON).unwrap();
    assert_eq!(held.picture(work(100, 1.0)), (100, 1.0));
    go.send(()).unwrap();
    assert!(ready.recv_timeout(Duration::from_millis(200)).is_err());
    assert_eq!(held.picture(work(100, 1.0)), (100, 1.0));
}
