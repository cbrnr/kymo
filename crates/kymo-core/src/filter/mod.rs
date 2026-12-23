//! Zero-phase high-pass, low-pass and band-pass filters for display.
//!
//! Butterworth filters of order 4, applied forward and backward as MNE's `raw.plot` does, so
//! nothing shifts in time. A run of samples without gaps is filtered on its own, extended at
//! its ends by odd reflection. Part of a run can be filtered from the samples around it alone
//! ([`Filter::context`]): what lies further away no longer matters for display.

mod bands;
mod design;

use std::f64::consts::TAU;
use std::ops::Range;

pub use bands::Filtering;
pub(crate) use bands::run_of;
use design::{Section, butterworth, gain_sqr};

/// The lowest cutoff, in Hz: lower ones ring for longer than a view can wait for.
pub const MIN_CUTOFF: f64 = 0.01;

/// The decay of the slowest part of a filter's ringing over its padding, as a power of e:
/// for a high-pass or low-pass, 4 periods of its cutoff.
const DECAY: f64 = 9.62;

/// What a filter lets pass, by its cutoffs in Hz (where a signal keeps half its amplitude,
/// as the filter runs twice).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    high_pass: Option<f64>,
    low_pass: Option<f64>,
}

/// Cutoffs that make no filter.
#[derive(Clone, Copy, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum BandError {
    #[error("cutoff {0} Hz is not a finite number of at least {MIN_CUTOFF} Hz")]
    InvalidCutoff(f64),
    #[error("the high-pass cutoff {high_pass} Hz is not below the low-pass cutoff {low_pass} Hz")]
    Empty { high_pass: f64, low_pass: f64 },
}

impl Band {
    /// No cutoffs: everything passes.
    pub const OPEN: Band = Band {
        high_pass: None,
        low_pass: None,
    };

    /// The band above `high_pass` and below `low_pass`; `None` leaves that side open.
    pub fn new(high_pass: Option<f64>, low_pass: Option<f64>) -> Result<Band, BandError> {
        for cutoff in [high_pass, low_pass].into_iter().flatten() {
            if !cutoff.is_finite() || cutoff < MIN_CUTOFF {
                return Err(BandError::InvalidCutoff(cutoff));
            }
        }
        if let (Some(high_pass), Some(low_pass)) = (high_pass, low_pass)
            && high_pass >= low_pass
        {
            return Err(BandError::Empty {
                high_pass,
                low_pass,
            });
        }
        Ok(Band {
            high_pass,
            low_pass,
        })
    }

    pub fn high_pass(&self) -> Option<f64> {
        self.high_pass
    }

    pub fn low_pass(&self) -> Option<f64> {
        self.low_pass
    }

    /// The band as it applies at `rate` samples per second: without the cutoffs at or above
    /// half the rate, where a low-pass would change nothing and a high-pass leave nothing.
    pub fn at_rate(&self, rate: f64) -> Band {
        let applies = |cutoff: &f64| *cutoff < rate / 2.0;
        Band {
            high_pass: self.high_pass.filter(applies),
            low_pass: self.low_pass.filter(applies),
        }
    }
}

/// A [`Band`]'s filter at one sampling rate.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    band: Band,
    sections: Vec<Section>,
    rate: f64,
    padding: u64,
}

impl Filter {
    /// The filter for `band` at `rate` samples per second; `None` if nothing of the band
    /// applies at that rate (see [`Band::at_rate`]).
    pub fn new(band: Band, rate: f64) -> Option<Filter> {
        let band = band.at_rate(rate);
        if band.high_pass.is_none() && band.low_pass.is_none() {
            return None;
        }
        let share = |cutoff: f64| cutoff / rate;
        let (sections, radius) = butterworth(band.high_pass.map(share), band.low_pass.map(share));
        Some(Filter {
            band,
            sections,
            rate,
            padding: (DECAY / -radius.ln()).ceil().max(1.0) as u64,
        })
    }

    /// The band as it applies at the filter's rate (see [`Band::at_rate`]).
    pub fn band(&self) -> Band {
        self.band
    }

    /// Samples on each side of a sample that its filtered value depends on; what lies beyond
    /// changes it by less than a display shows.
    pub fn padding(&self) -> u64 {
        self.padding
    }

    /// The share of the amplitude left at `frequency` (in Hz) after both passes.
    pub fn gain(&self, frequency: f64) -> f64 {
        gain_sqr(&self.sections, TAU * frequency / self.rate)
    }

    /// The samples needed to filter `span` of a run of `run_len` samples: `span` and the
    /// [`padding`](Self::padding) on both sides, as far as the run goes.
    pub fn context(&self, run_len: u64, span: &Range<u64>) -> Range<u64> {
        span.start.saturating_sub(self.padding)..span.end.saturating_add(self.padding).min(run_len)
    }

    /// The filtered samples `span` of a run of `run_len` samples, `L` channels at once.
    /// `samples` are the run's samples [`context`](Self::context), which must all be finite.
    /// Where the context reaches an end of the run, the run goes on as its odd reflection
    /// there.
    ///
    /// # Panics
    /// If `span` isn't in the run or `samples` aren't as many as its context.
    pub fn apply<const L: usize>(
        &self,
        run_len: u64,
        span: Range<u64>,
        samples: &[[f64; L]],
    ) -> Vec<[f64; L]> {
        assert!(
            span.start <= span.end && span.end <= run_len,
            "{span:?} is not in a run of {run_len} samples"
        );
        let context = self.context(run_len, &span);
        assert_eq!(
            samples.len() as u64,
            context.end - context.start,
            "samples of {context:?}"
        );
        if span.is_empty() {
            return Vec::new();
        }
        let ends = [context.start == 0, context.end == run_len];
        let first = (span.start - context.start) as usize;
        let keep = first..first + (span.end - span.start) as usize;
        self.filter(samples.len(), |i| samples[i], ends, keep)
    }

    /// The filtered samples `keep` of `n` samples (at least one), given by `sample`: a whole
    /// run or part of one. At the ends in `ends` (the first and the last sample) the run
    /// ends too, and is reflected.
    pub(crate) fn filter<const L: usize>(
        &self,
        n: usize,
        sample: impl Fn(usize) -> [f64; L],
        ends: [bool; 2],
        keep: Range<usize>,
    ) -> Vec<[f64; L]> {
        let reflected = self.padding.min(n as u64 - 1) as usize;
        let [before, after] = ends.map(|end| if end { reflected } else { 0 });
        let mirror = |end: [f64; L], i: usize| {
            let v = sample(i);
            std::array::from_fn(|l| 2.0 * end[l] - v[l])
        };
        let (first, last) = (sample(0), sample(n - 1));
        let mut x: Vec<[f64; L]> = buffer(before + n + after);
        x.extend((1..=before).rev().map(|i| mirror(first, i)));
        x.extend((0..n).map(&sample));
        x.extend((1..=after).map(|i| mirror(last, n - 1 - i)));

        self.pass(&mut x, false);
        self.pass(&mut x, true);

        x.truncate(before + keep.end);
        x.drain(..before + keep.start);
        x
    }

    /// Runs the sections over `x`, from its end if `backward`, starting as if its first
    /// value had always been there.
    fn pass<const L: usize>(&self, x: &mut [[f64; L]], backward: bool) {
        // As many sections as a filter of one or two cutoffs has, so the loop over them is
        // unrolled; see `run`.
        let mut rest = &self.sections[..];
        while let Some((now, later)) = rest
            .split_first_chunk::<4>()
            .map(|(now, later)| (Now::Four(now), later))
            .or_else(|| {
                let (now, later) = rest.split_first_chunk::<2>()?;
                Some((Now::Two(now), later))
            })
            .or_else(|| {
                let (now, later) = rest.split_first_chunk::<1>()?;
                Some((Now::One(now), later))
            })
        {
            match (now, backward) {
                (Now::Four(s), false) => run(s, x.iter_mut()),
                (Now::Four(s), true) => run(s, x.iter_mut().rev()),
                (Now::Two(s), false) => run(s, x.iter_mut()),
                (Now::Two(s), true) => run(s, x.iter_mut().rev()),
                (Now::One(s), false) => run(s, x.iter_mut()),
                (Now::One(s), true) => run(s, x.iter_mut().rev()),
            }
            rest = later;
        }
    }
}

/// An empty vector with room for `len` values and more, up to a power of two. What filtering
/// needs is large and varies with the cutoffs; in a few sizes, the allocator can reuse what
/// was freed before, instead of keeping it beside each new one, as macOS's does.
pub(crate) fn buffer<T>(len: usize) -> Vec<T> {
    Vec::with_capacity(len.next_power_of_two())
}

/// Sections run in one go.
enum Now<'a> {
    Four(&'a [Section; 4]),
    Two(&'a [Section; 2]),
    One(&'a [Section; 1]),
}

/// Runs `sections`, one after the other, over `x` (transposed direct form II). All in one
/// go over `x`, which may be much larger than the processor's caches.
fn run<'a, const S: usize, const L: usize>(
    sections: &[Section; S],
    mut x: impl Iterator<Item = &'a mut [f64; L]>,
) {
    let mut state = [([0.0; L], [0.0; L]); S];
    let step = |v: &mut [f64; L], state: &mut [([f64; L], [f64; L]); S]| {
        for (Section { b, a1, a2 }, (s1, s2)) in sections.iter().zip(state) {
            for l in 0..L {
                let u = v[l];
                let y = b[0] * u + s1[l];
                s1[l] = b[1] * u - a1 * y + s2[l];
                s2[l] = b[2] * u - a2 * y;
                v[l] = y;
            }
        }
    };
    let Some(first) = x.next() else {
        return;
    };
    // Where a constant input settles, from section to section.
    let mut constant = *first;
    for (Section { b, a1, a2 }, (s1, s2)) in sections.iter().zip(&mut state) {
        let gain = (b[0] + b[1] + b[2]) / (1.0 + a1 + a2);
        *s2 = constant.map(|u| (b[2] - a2 * gain) * u);
        *s1 = std::array::from_fn(|l| (b[1] - a1 * gain) * constant[l] + s2[l]);
        constant = constant.map(|u| gain * u);
    }
    step(first, &mut state);
    for v in x {
        step(v, &mut state);
    }
}
