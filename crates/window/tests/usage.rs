use proven_link::Limit;
use proven_window::usage::{context, count, limit, percent};

#[test]
fn numbers_are_short() {
    let all =
        [(0, "0"), (999, "999"), (18_197, "18k"), (999_499, "999k"), (999_500, "1M"), (1_240_000, "1.2M")];
    for (n, text) in all {
        assert_eq!(count(n), text);
    }
    assert_eq!(context((18_197, 400_000)), "18k of 400k tokens, 5%");
    assert_eq!([percent((1999, 2000)), percent((5, 2)), percent((1, 0))], [99, 100, 100]);
}

#[test]
fn a_limit_says_when_it_begins_again() {
    let at = |resets| limit(Limit { percent: 83, resets }, 1000);
    let words = |t: &str| Some(format!("83% used, begins again in {t}"));
    assert_eq!(at(1000), None);
    assert_eq!(at(1001), words("1 min"));
    assert_eq!(at(1000 + 7800), words("2 h 10 min"));
    assert_eq!(at(1000 + 90_000), words("1 day 1 h"));
    assert_eq!(at(1000 + 3 * 86_400), words("3 days 0 h"));
}
