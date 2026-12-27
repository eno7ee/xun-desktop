use std::rc::Rc;

pub const SAMPLE_CAPACITY: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateSample {
    pub up: f64,
    pub down: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RateHistory {
    samples: Rc<Vec<Option<RateSample>>>,
}

impl RateHistory {
    pub fn new() -> Self {
        Self {
            samples: Rc::new(Vec::with_capacity(SAMPLE_CAPACITY)),
        }
    }

    pub fn push(&mut self, sample: RateSample) {
        self.push_slot(Some(sample));
    }

    pub(crate) fn push_gap(&mut self) {
        self.push_slot(None);
    }

    pub(crate) fn latest(&self) -> Option<RateSample> {
        self.samples.last().copied().flatten()
    }

    fn push_slot(&mut self, sample: Option<RateSample>) {
        let samples = Rc::make_mut(&mut self.samples);
        if samples.len() == SAMPLE_CAPACITY {
            samples.remove(0);
        }
        samples.push(sample);
    }

    pub(crate) fn shared_slots(&self) -> Rc<Vec<Option<RateSample>>> {
        self.samples.clone()
    }

    pub fn clear(&mut self) {
        Rc::make_mut(&mut self.samples).clear();
    }

    pub fn samples(&self) -> Vec<RateSample> {
        self.samples.iter().flatten().copied().collect()
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn peak(&self) -> f64 {
        self.samples
            .iter()
            .flatten()
            .map(|sample| sample.up.max(sample.down))
            .fold(0.0, f64::max)
    }
}

impl Default for RateHistory {
    fn default() -> Self {
        Self::new()
    }
}

pub fn normalized_points(
    samples: &[RateSample],
    peak: f64,
    width: f32,
    height: f32,
) -> Vec<(f32, f32)> {
    if samples.len() < 2 || width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let span = peak.max(1.0);
    let last = (samples.len() - 1) as f32;
    samples
        .iter()
        .enumerate()
        .map(|(index, sample)| {
            let x = width * index as f32 / last;
            let ratio = (sample.down / span).clamp(0.0, 1.0);
            (x, height - height * ratio as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(value: f64) -> RateSample {
        RateSample {
            up: value,
            down: value,
        }
    }

    #[test]
    fn gaps_take_space_without_becoming_zero_samples() {
        let mut history = RateHistory::new();
        history.push(sample(8.0));
        history.push_gap();
        history.push(sample(0.0));
        assert_eq!(
            history.shared_slots().as_slice(),
            &[Some(sample(8.0)), None, Some(sample(0.0))]
        );
        assert_eq!(history.peak(), 8.0);
        for _ in 0..SAMPLE_CAPACITY {
            history.push_gap();
        }
        assert_eq!(history.len(), SAMPLE_CAPACITY);
        assert!(history.samples().is_empty());
    }

    #[test]
    fn capacity_keeps_the_newest_samples() {
        let mut history = RateHistory::new();
        for value in 0..SAMPLE_CAPACITY as u32 + 5 {
            history.push(sample(f64::from(value)));
        }
        assert_eq!(history.len(), SAMPLE_CAPACITY);
        let samples = history.samples();
        assert_eq!(samples.first().map(|s| s.up), Some(5.0));
        assert_eq!(
            samples.last().map(|s| s.up),
            Some((SAMPLE_CAPACITY + 4) as f64)
        );
    }

    #[test]
    fn clearing_drops_every_sample_so_the_next_run_starts_flat() {
        let mut history = RateHistory::new();
        history.push(sample(10.0));
        history.push(sample(20.0));
        history.clear();
        assert!(history.is_empty());
        assert_eq!(history.peak(), 0.0);
    }

    #[test]
    fn peak_reads_the_largest_channel_of_any_sample() {
        let mut history = RateHistory::new();
        history.push(RateSample { up: 1.0, down: 9.0 });
        history.push(RateSample { up: 4.0, down: 2.0 });
        assert_eq!(history.peak(), 9.0);
    }

    #[test]
    fn empty_history_reports_no_peak() {
        assert_eq!(RateHistory::new().peak(), 0.0);
    }

    #[test]
    fn normalized_points_span_the_full_width_and_flip_the_y_axis() {
        let samples = [
            RateSample { up: 0.0, down: 0.0 },
            RateSample {
                up: 0.0,
                down: 50.0,
            },
            RateSample {
                up: 0.0,
                down: 100.0,
            },
        ];
        let points = normalized_points(&samples, 100.0, 100.0, 40.0);
        assert_eq!(points.len(), 3);
        assert_eq!(points[0], (0.0, 40.0));
        assert_eq!(points[1], (50.0, 20.0));
        assert_eq!(points[2], (100.0, 0.0));
    }

    #[test]
    fn normalized_points_refuse_degenerate_inputs() {
        let samples = [sample(1.0)];
        assert!(normalized_points(&samples, 1.0, 100.0, 20.0).is_empty());
        let two = [sample(1.0), sample(2.0)];
        assert!(normalized_points(&two, 2.0, 0.0, 20.0).is_empty());
    }

    #[test]
    fn normalized_points_clamp_values_above_the_peak() {
        let samples = [
            RateSample {
                up: 0.0,
                down: 10.0,
            },
            RateSample {
                up: 0.0,
                down: 5_000.0,
            },
        ];
        let points = normalized_points(&samples, 100.0, 10.0, 10.0);
        assert_eq!(points[1].1, 0.0);
    }
}
