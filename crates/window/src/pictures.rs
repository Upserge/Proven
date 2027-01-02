//! The pictures of the days: which ones there are, and what each is called.
use proven_link::{Day, Picture};

#[derive(Debug, Default)]
pub struct Pictures {
    /// As the background process said last. It can be of an earlier day.
    latest: Option<Picture>,
    /// The days before, once they were asked for, the newest first.
    days: Vec<Day>,
}

impl Pictures {
    pub fn latest(&mut self, p: Option<Picture>) {
        self.latest = p;
    }

    pub fn days(&mut self, days: Vec<Day>) {
        self.days = days;
    }

    /// The picture of this day, which is a bare canvas until something is finished.
    pub fn of(&self, today: i32) -> Option<Picture> {
        let p = self.latest?;
        Some(if p.day.day == today { p } else { Picture { day: Day { day: today, layers: 0 }, ..p } })
    }

    /// All of them, the newest first. Today has one from the beginning. A day on which nothing was finished
    /// is not in it.
    pub fn all(&self, today: i32) -> Vec<Picture> {
        let Some(now) = self.of(today) else { return vec![] };
        // What was asked for earlier may be older than what was said since.
        let latest = self.latest.filter(|p| p.day.day != today && p.day.layers > 0);
        let known = |d: &&Day| d.day != today && latest.is_none_or(|l| l.day.day != d.day);
        let before = self.days.iter().filter(known).map(|d| Picture { day: *d, ..now });
        let mut all: Vec<_> = [now].into_iter().chain(latest).chain(before).collect();
        all.sort_by_key(|p| std::cmp::Reverse(p.day.day));
        all
    }
}

/// "Jan 2, 2027", for a number of days since 1970.
pub fn date(day: i32) -> String {
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    // Years that begin in March have their odd day at the end, and come round every 400 years.
    let days = i64::from(day) + 719_468;
    let (times, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = (month + 2) % 12;
    format!("{} {day}, {}", MONTHS[month as usize], year + times * 400 + i64::from(month < 2))
}
