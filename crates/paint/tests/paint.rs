use proven_paint::{picture, Canvas, Layer, Scene, Technique, LAYERS};

fn sum(c: &Canvas) -> u64 {
    c.pixels
        .as_flattened()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3))
}

/// People keep these pictures, so if this fails, do not change the numbers: paint the old days as before.
#[test]
fn a_day_looks_the_same_for_ever_and_everywhere() {
    let sums: Vec<_> = (0..5)
        .map(|day| (Scene::new(7, day).technique, sum(&picture(&Scene::new(7, day), 700, 5))))
        .collect();
    use Technique::*;
    let known = [
        (Threads, 3684797189424365287),
        (Wash, 18287087843886307945),
        (Brush, 13756976891647214271),
        (Pixels, 9425069615651781557),
        (Dots, 12828920707803130078),
    ];
    assert_eq!(sums, known);
}

#[test]
fn no_day_repeats_the_technique_of_the_day_before() {
    for seed in 0..50 {
        let all: Vec<_> = (-20..40).map(|d| Scene::new(seed, d).technique).collect();
        assert!(all.windows(2).all(|w| w[0] != w[1]), "{seed}: {all:?}");
    }
}

#[test]
fn every_layer_can_be_seen() {
    for day in 0..5 {
        let s = Scene::new(3, day);
        let all: Vec<_> = (0..=LAYERS).map(|n| sum(&picture(&s, 700, n))).collect();
        assert!(all.windows(2).all(|w| w[0] != w[1]), "{:?}", s.technique);
        assert_eq!(sum(&picture(&s, 700, LAYERS)), sum(&picture(&s, 700, LAYERS + 1)));
    }
}

/// The window paints a new layer bit by bit.
#[test]
fn a_layer_in_parts_is_the_same_as_at_once() {
    for day in 0..5 {
        let s = Scene::new(3, day);
        // Large enough for several threads.
        let (mut parts, l) = (picture(&s, 1300, 1), Layer::new(&s, 1300, 1));
        for i in 0..7 {
            parts.add(&l, l.part(i as f32 / 7.0)..l.part((i + 1) as f32 / 7.0));
        }
        assert_eq!(sum(&parts), sum(&picture(&s, 1300, 2)), "{:?}", s.technique);
    }
}

#[test]
fn any_size_can_be_painted() {
    for day in 0..5 {
        let s = Scene::new(u64::MAX, i32::MIN + day);
        for width in [0, 1, 2, 3, 599, 600, 601] {
            let c = picture(&s, width, LAYERS);
            assert_eq!(c.pixels.len(), c.width as usize * c.height as usize);
            assert!(c.pixels.iter().all(|p| p[3] == 255));
        }
        for (w, h) in [(0, 0), (1, 1), (740, 22)] {
            assert_eq!(Canvas::stroke(&s, w, h).pixels.len(), (w.max(1) * h.max(1)) as usize);
        }
    }
}
