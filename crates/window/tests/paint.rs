#![allow(clippy::unwrap_used)]
use proven_window::paint::*;

/// The theme, whether it is dark, what is below, and the words on it, as in parts.slint.
fn grounds() -> Vec<(usize, bool, Rgb, Vec<Rgb>)> {
    let looks = include_str!("../ui/parts.slint");
    let all: Vec<&str> = looks.lines().filter(|l| l.trim_start().starts_with("{ page:")).collect();
    let mut out = Vec::new();
    for (i, line) in all.iter().enumerate().skip(10) {
        let of = |name: &str| {
            let at = line.find(&format!("{name}: #")).unwrap() + name.len() + 3;
            rgb(u32::from_str_radix(&line[at..at + 6], 16).unwrap())
        };
        for (below, words) in
            [("side", vec!["faint", "accent"]), ("mine", vec!["ink", "faint"]), ("accent", vec!["words"])]
        {
            out.push((i / 2, i % 2 == 1, of(below), words.into_iter().map(of).collect()));
        }
    }
    assert_eq!(out.len(), 4 * 2 * 3);
    out
}

#[test]
fn words_can_be_read_on_every_painted_ground() {
    let mut bad = Vec::new();
    for (theme, dark, below, words) in grounds() {
        let (technique, all) = paints(theme, dark).unwrap();
        for (width, height) in [(528, 1520), (900, 80), (68, 68)] {
            let paints = for_words(technique, &all, below, &words);
            let work = Work {
                technique,
                motif: Motif::Ground,
                width,
                height,
                scale: 2.0,
                paints,
                paper: below,
                dark,
            };
            let least = work
                .paint()
                .iter()
                .flat_map(|p| words.iter().map(|w| contrast(p.map(f32::from), *w)))
                .fold(f32::MAX, f32::min);
            if least < 4.5 {
                bad.push(format!("{technique:?} dark={dark} {width}x{height} below={below:?}: {least:.2}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn nothing_is_too_small_to_paint() {
    for theme in 5..9 {
        let (technique, paints) = paints(theme, true).unwrap();
        for (width, height) in [(0, 0), (1, 1), (3, 200), (200, 3)] {
            for motif in [Motif::Scene, Motif::Ground, Motif::Moving(0.5)] {
                for scale in [0.5, 1.0, 1.25, 3.0] {
                    let work = Work {
                        technique,
                        motif,
                        width,
                        height,
                        scale,
                        paints: paints.clone(),
                        paper: [0.0; 3],
                        dark: true,
                    };
                    assert_eq!(work.paint().len(), width * height);
                }
            }
        }
    }
}

/// Half a round of the "Working" bar puts the middle's colour at the ends, and the other way.
#[test]
fn colour_goes_past_in_every_look() {
    for theme in 5..=8 {
        for dark in [false, true] {
            let (technique, all) = paints(theme, dark).unwrap();
            let bar = |phase| {
                let (width, height) = (216, 20);
                let motif = Motif::Moving(phase);
                let paper = [if dark { 20.0 } else { 240.0 }; 3];
                let pixels =
                    Work { technique, motif, width, height, scale: 2.0, paints: all.clone(), paper, dark }
                        .paint();
                let mean = |from: usize| -> Rgb {
                    let part = pixels.chunks(width).flat_map(|row| &row[from..from + 20]);
                    part.fold([0.0; 3], |a: Rgb, p| std::array::from_fn(|i| a[i] + f32::from(p[i]) / 400.0))
                };
                [mean(0), mean(98)]
            };
            let far = |a: Rgb, b: Rgb| (0..3).map(|i| (a[i] - b[i]).abs()).sum::<f32>();
            let ([end, middle], [later_end, later_middle]) = (bar(0.0), bar(0.5));
            let least = far(end, middle).min(far(later_end, later_middle)).min(far(end, later_end));
            assert!(least > 60.0, "theme {theme}, dark {dark}: {least}");
        }
    }
}
