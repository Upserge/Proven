//! How full a conversation is and how much of the person's plan is used, in words.
use proven_link::{Limit, Span};

/// "850", "18k", "1.2M".
pub fn count(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..999_500 => format!("{}k", (n + 500) / 1000),
        _ => {
            let tenths = (n + 50_000) / 100_000;
            match tenths % 10 {
                0 => format!("{}M", tenths / 10),
                t => format!("{}.{t}M", tenths / 10),
            }
        }
    }
}

/// How much of it is used, from 0 to 1.
pub fn part((used, most): (u64, u64)) -> f32 {
    (used as f32 / most.max(1) as f32).clamp(0.0, 1.0)
}

/// Rounded down when it is nearly full, so that "100%" is really all of it.
pub fn percent(context: (u64, u64)) -> u32 {
    let p = part(context) * 100.0;
    (if p > 99.0 { p } else { p.round() }) as u32
}

pub fn context(c: (u64, u64)) -> String {
    format!("{} of {} tokens, {}%", count(c.0), count(c.1), percent(c))
}

pub fn name(span: Span) -> &'static str {
    match span {
        Span::FiveHours => "5-hour limit",
        Span::Week => "Weekly limit",
    }
}

/// `None` once it began again, because then nobody knows how much is used. `now` is in seconds since 1970.
pub fn limit(l: Limit, now: u64) -> Option<String> {
    let left = l.resets.checked_sub(now).filter(|s| *s > 0)?.div_ceil(60);
    let (days, hours, minutes) = (left / 1440, left / 60 % 24, left % 60);
    let left = match (days, hours, minutes) {
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (1, h, _) => format!("1 day {h} h"),
        (d, h, _) => format!("{d} days {h} h"),
    };
    Some(format!("{}% used, begins again in {left}", l.percent))
}
