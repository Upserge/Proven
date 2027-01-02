use proven_link::{Day, Picture};
use proven_window::pictures::{date, Pictures};

#[test]
fn days_have_their_names() {
    let all = [
        (0, "Jan 1, 1970"),
        (-1, "Dec 31, 1969"),
        (11_016, "Feb 29, 2000"),
        (11_017, "Mar 1, 2000"),
        (20_820, "Jan 2, 2027"),
        (20_819, "Jan 1, 2027"),
        (20_818, "Dec 31, 2026"),
    ];
    for (day, name) in all {
        assert_eq!(date(day), name);
    }
}

fn picture(day: i32, layers: u8) -> Picture {
    Picture { seed: 5, day: Day { day, layers } }
}

#[test]
fn a_new_day_begins_with_a_bare_canvas_and_a_day_off_leaves_no_gap() {
    let mut p = Pictures::default();
    assert!(p.of(9).is_none() && p.all(9).is_empty(), "nobody said anything yet");
    p.latest(Some(picture(9, 3)));
    assert_eq!(p.of(9), Some(picture(9, 3)));
    assert_eq!(p.of(12), Some(picture(12, 0)));
    // Asked for before the newest layer.
    p.days([(9, 2), (5, 8)].map(|(day, layers)| Day { day, layers }).to_vec());
    assert_eq!(p.all(9), [picture(9, 3), picture(5, 8)]);
    assert_eq!(p.all(12), [picture(12, 0), picture(9, 3), picture(5, 8)]);
}
