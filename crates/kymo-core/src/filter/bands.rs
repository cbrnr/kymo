//! Which channels of a recording are filtered, and how.

use std::sync::Arc;

use super::{Band, Filter};
use crate::{Channel, ChannelId, ChannelKind, Grid, Recording};

/// A filtered signal derived from a recording: a filter, or none, for each of its channels.
/// Two are equal if they give every channel the same values.
#[derive(Clone, Debug, PartialEq)]
pub struct Filtering {
    /// By channel id; channels of one band and rate share their filter.
    filters: Vec<Option<Arc<Filter>>>,
}

impl Filtering {
    /// Filters each channel of `recording` with the band `band` gives it. Some stay as they
    /// are whatever their band: stim channels, whose tiles hold codes; channels on an
    /// irregular time base, as a filter needs evenly spaced samples; and those at a rate too
    /// low for the band (see [`Band::at_rate`]).
    pub fn new(recording: &Recording, band: impl Fn(ChannelId) -> Option<Band>) -> Filtering {
        // Per grid rate and band; as many as channel types at most, as a rule.
        let mut designed: Vec<(f64, Band, Option<Arc<Filter>>)> = Vec::new();
        let filters = recording
            .channels()
            .iter()
            .enumerate()
            .map(|(c, channel)| {
                let grid = recording.grid(channel.grid);
                if channel.kind == ChannelKind::STIM || grid.times().is_some() {
                    return None;
                }
                let (rate, band) = (grid.rate(), band(ChannelId(c as u32))?);
                if let Some((.., filter)) =
                    designed.iter().find(|(r, b, _)| *r == rate && *b == band)
                {
                    return filter.clone();
                }
                let filter = Filter::new(band, rate).map(Arc::new);
                designed.push((rate, band, filter.clone()));
                filter
            })
            .collect();
        Filtering { filters }
    }

    /// The filter of `channel`; `None` if it isn't filtered.
    pub fn filter(&self, channel: ChannelId) -> Option<&Filter> {
        self.shared(channel).map(Arc::as_ref)
    }

    pub(crate) fn shared(&self, channel: ChannelId) -> Option<&Arc<Filter>> {
        self.filters.get(channel.0 as usize)?.as_ref()
    }

    /// Whether no channel is filtered.
    pub fn is_empty(&self) -> bool {
        self.filters.iter().all(Option::is_none)
    }

    /// The longest padding (see [`Filter::padding`]) among `channels`; 0 if none is filtered.
    pub fn padding(&self, channels: &[ChannelId]) -> u64 {
        channels
            .iter()
            .filter_map(|&c| self.filter(c))
            .map(Filter::padding)
            .max()
            .unwrap_or(0)
    }

    /// Gain and offset that turn the values in the tiles of channel `id` (`channel`) into
    /// the values shown: [`Channel::tile_scaling`], without the offset where a high-pass
    /// has removed it.
    pub fn tile_scaling(&self, id: ChannelId, channel: &Channel) -> (f64, f64) {
        let (gain, offset) = channel.tile_scaling();
        match self.filter(id) {
            Some(filter) if filter.band().high_pass().is_some() => (gain, 0.0),
            _ => (gain, offset),
        }
    }
}

/// The run of evenly spaced samples without a gap that holds `sample` of `grid`, which must
/// be present: what is filtered as one. `None` for an irregular time base.
pub(crate) fn run_of(grid: &Grid, sample: u64) -> Option<std::ops::Range<u64>> {
    let segments = grid.segments();
    let segment = segments.get(segments.partition_point(|s| s.end <= sample))?;
    let even = grid.regular_run(sample)?.samples;
    Some(segment.start.max(even.start)..segment.end.min(even.end))
}
