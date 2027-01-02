//! Times the painting, and with a folder as argument writes some pictures there to look at, as PPM files.
use proven_paint::{picture, Canvas, Layer, Scene, LAYERS};
use std::time::Instant;

fn main() -> std::io::Result<()> {
    let folder = std::env::args().nth(1);
    for day in 0..5 {
        let s = Scene::new(7, day);
        let time = |w: u32| {
            let runs = (0..9).map(|_| {
                let t = Instant::now();
                std::hint::black_box(picture(&s, w, LAYERS));
                t.elapsed().as_micros()
            });
            runs.min().unwrap_or_default()
        };
        let t = Instant::now();
        let n: u128 = (0..20)
            .map(|_| (0..LAYERS).for_each(|i| drop(std::hint::black_box(Layer::new(&s, 496, i)))))
            .map(|()| 1)
            .sum();
        println!("marks {} us", t.elapsed().as_micros() / n);
        println!("{:?}: {} us at 1700 wide, {} us at 248", s.technique, time(1700), time(248));
    }
    let Some(folder) = folder else { return Ok(()) };
    let save = |name: String, c: &Canvas| {
        let head = format!("P6 {} {} 255\n", c.width, c.height).into_bytes();
        let body = c.pixels.iter().flat_map(|p| {
            let a = u32::from(p[3]);
            [0, 1, 2].map(|i| ((u32::from(p[i]) * a + 255 * (255 - a)) / 255) as u8)
        });
        std::fs::write(format!("{folder}/{name}.ppm"), head.into_iter().chain(body).collect::<Vec<_>>())
    };
    for day in 0..24 {
        let s = Scene::new(7, day);
        for layers in [0, 1, 3, LAYERS] {
            save(format!("{day:02}-{layers}"), &picture(&s, 700, layers))?;
        }
        save(format!("{day:02}-small"), &picture(&s, 248, 5))?;
        save(format!("{day:02}-stroke"), &Canvas::stroke(&s, 740, 22))?;
    }
    Ok(())
}
