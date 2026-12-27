//! The most recent events of all threads, already written out for sending.
//!
//! Every window reads from this one list at its own pace. A window that is slow or frozen costs
//! nothing: it misses events that are dropped here, and then gets the whole state instead.
use std::collections::VecDeque;
use std::sync::Arc;

pub struct Log {
    lines: VecDeque<Arc<str>>,
    /// The number of the oldest line still here.
    first: u64,
    size: usize,
    most: usize,
}

impl Log {
    pub fn new(most: usize) -> Self {
        Self { lines: VecDeque::new(), first: 1, size: 0, most }
    }

    /// The number of the newest event. 0 before the first.
    pub fn last(&self) -> u64 {
        self.first + self.lines.len() as u64 - 1
    }

    pub fn add(&mut self, line: String) {
        self.size += line.len();
        self.lines.push_back(line.into());
        while self.size > self.most && self.lines.len() > 1 {
            if let Some(old) = self.lines.pop_front() {
                self.size -= old.len();
                self.first += 1;
            }
        }
    }

    /// Drops every line, because some of them must not be sent any more.
    pub fn clear(&mut self) {
        self.first += self.lines.len() as u64;
        self.lines.clear();
        self.size = 0;
    }

    /// Lines after number `seen`, up to roughly `most` bytes, the number of the last of them, and
    /// whether any were missed.
    pub fn after(&self, seen: u64, most: usize) -> (Vec<Arc<str>>, u64, bool) {
        let from = (seen + 1).max(self.first);
        let mut size = 0;
        let lines: Vec<_> = self
            .lines
            .iter()
            .skip((from - self.first) as usize)
            .take_while(|l| {
                let fits = size == 0 || size + l.len() <= most;
                size += l.len();
                fits
            })
            .cloned()
            .collect();
        let last = from + lines.len() as u64 - 1;
        (lines, last, from > seen + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reader_gets_every_line_or_is_told() {
        let mut log = Log::new(100);
        let mut seen = 0;
        assert_eq!(log.after(0, 50), (vec![], 0, false));
        for i in 1..=50_u64 {
            log.add(format!("{i:010}"));
            assert_eq!(log.last(), i);
            if i % 3 == 0 {
                while seen < i {
                    let (lines, last, missed) = log.after(seen, 15);
                    assert!(!missed && lines.len() == 1);
                    assert_eq!(*lines[0], *format!("{:010}", seen + 1));
                    seen = last;
                }
            }
        }
        let (lines, last, missed) = log.after(5, 1000);
        assert!(missed && last == 50 && lines.len() == 10);
        log.add("x".repeat(500));
        assert_eq!(log.after(50, 10).0.len(), 1, "one that is too big still arrives");
        log.clear();
        assert_eq!((log.after(50, 10), log.after(51, 10)), ((vec![], 51, true), (vec![], 51, false)));
    }
}
