use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Readings on an even time grid, kept only while the app is open. Gaps are `NaN`.
#[derive(Clone, Debug)]
pub struct History {
    step: Duration,
    keep: usize,
    start: Option<Instant>,
    slot: u128,
    values: VecDeque<f64>,
}

/// Readings come "about" every step, so a gap this small is not a real one.
const JITTER: u128 = 3;

impl History {
    pub fn new(step: Duration, keep: usize) -> Self {
        Self {
            step,
            keep,
            start: None,
            slot: 0,
            values: VecDeque::new(),
        }
    }

    pub fn push(&mut self, now: Instant, value: f64) {
        let start = *self.start.get_or_insert(now);
        let slot = now.duration_since(start).as_nanos() / self.step.as_nanos().max(1);
        let gap = slot.saturating_sub(self.slot);
        self.slot = slot;
        if gap == 0 {
            self.values.pop_back();
        }
        let filler = if gap <= JITTER { value } else { f64::NAN };
        let missing = gap.saturating_sub(1).min(self.keep as u128) as usize;
        self.values.extend(std::iter::repeat_n(filler, missing));
        self.values.push_back(value);
        while self.values.len() > self.keep {
            self.values.pop_front();
        }
    }

    /// The newest `count` readings, oldest first. Shorter when there are fewer.
    pub fn last(&self, count: usize) -> Vec<f64> {
        let skip = self.values.len().saturating_sub(count);
        self.values.iter().skip(skip).copied().collect()
    }

    /// The newest `span` steps stretched or squeezed over `columns` samples.
    pub fn resampled(&self, span: usize, columns: usize) -> Vec<f64> {
        let span = span.max(1);
        (0..columns)
            .map(|column| {
                let back = span - column * span / columns.max(1);
                self.values
                    .len()
                    .checked_sub(back)
                    .and_then(|i| self.values.get(i))
                    .copied()
                    .unwrap_or(f64::NAN)
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_gaps_stay_empty_and_short_ones_are_bridged() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut history = History::new(Duration::from_secs(1), 100);
        history.push(at(0), 1.0);
        history.push(at(400), 2.0);
        history.push(at(2100), 3.0);
        assert_eq!(history.last(9), [2.0, 3.0, 3.0]);
        history.push(at(12_100), 4.0);
        assert_eq!(history.len(), 13);
        assert!(history.last(5)[..4].iter().all(|v| v.is_nan()));
    }

    #[test]
    fn resampling_leaves_the_unknown_past_empty() {
        let start = Instant::now();
        let mut history = History::new(Duration::from_secs(1), 100);
        for i in 0..5 {
            history.push(start + Duration::from_secs(i), 50.0);
        }
        let samples = history.resampled(10, 20);
        assert!(samples[..10].iter().all(|v| v.is_nan()));
        assert!(samples[10..].iter().all(|v| *v == 50.0));
    }
}
