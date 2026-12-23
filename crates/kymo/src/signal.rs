//! What the traces show of each channel: its signal as recorded, or filtered for display.
//!
//! [`Filters`] are what is set, a band per channel type. For a recording they give a
//! [`Signal`], in which some channels are filtered and the others are as recorded; tiles of
//! both can lie in the same channel block, each drawn only for its own channels. A
//! [`Picture`] is what the tile cache holds of a signal for a view. Where a filtered channel
//! has nothing yet, it has the recorded envelope to draw faded, so it is never taken for
//! filtered.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use kymo_core::filter::{Band, Filtering};
use kymo_core::service::TileService;
use kymo_core::tile::{Loading, Placed, Query, SignalVersion, TileCache, View, query};
use kymo_core::{ChannelId, ChannelKind, Recording};

use crate::render::{Frame, Scene, faded};

/// How opaque the recorded signal is drawn where the filtered one isn't there yet.
pub const FADED: f64 = 0.35;

/// The band each channel type is filtered with; types without one aren't filtered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filters {
    bands: HashMap<ChannelKind, Band>,
}

impl Filters {
    /// Filters channels of type `kind` with `band`, or not at all.
    pub fn set(&mut self, kind: ChannelKind, band: Option<Band>) {
        match band {
            Some(band) => self.bands.insert(kind, band),
            None => self.bands.remove(&kind),
        };
    }

    pub fn band(&self, kind: &ChannelKind) -> Option<Band> {
        self.bands.get(kind).copied()
    }

    /// The signal these give for the recording of `service`, whose channels have the types
    /// `kind_of`. Channels that can't be filtered stay as recorded (see [`Filtering::new`]).
    pub fn signal<'a>(
        &self,
        service: &TileService,
        kind_of: impl Fn(ChannelId) -> &'a ChannelKind,
    ) -> Signal {
        if self.bands.is_empty() {
            return Signal::default();
        }
        let filtering = Filtering::new(service.recording(), |c| self.band(kind_of(c)));
        let version = service.filtered(filtering);
        Signal {
            version,
            filtering: service.filtering(version),
        }
    }
}

/// The signal of every channel of a recording, as recorded by default.
#[derive(Clone, Debug, Default)]
pub struct Signal {
    version: SignalVersion,
    filtering: Option<Arc<Filtering>>,
}

impl PartialEq for Signal {
    /// A tile service gives equal signals the same version.
    fn eq(&self, other: &Signal) -> bool {
        self.version == other.version
    }
}

impl Signal {
    /// The signal whose filtered channels have tiles of `version`, filtered as `filtering`.
    pub fn new(version: SignalVersion, filtering: Arc<Filtering>) -> Signal {
        Signal {
            version,
            filtering: Some(filtering),
        }
    }

    /// The version of the filtered channels' tiles; raw if there are none.
    pub fn version(&self) -> SignalVersion {
        self.version
    }

    /// Whether any channel is filtered.
    pub fn is_filtered(&self) -> bool {
        self.filtering.is_some()
    }

    /// Whether `channel` is filtered.
    pub fn filters(&self, channel: ChannelId) -> bool {
        self.band(channel).is_some()
    }

    /// The band `channel` is filtered with.
    pub fn band(&self, channel: ChannelId) -> Option<Band> {
        Some(self.filtering.as_ref()?.filter(channel)?.band())
    }

    /// Whether a high-pass has removed `channel`'s offset, so its values lie around 0.
    pub fn high_passed(&self, channel: ChannelId) -> bool {
        self.band(channel).is_some_and(|b| b.high_pass().is_some())
    }

    /// The version of the tiles that hold `channel`.
    pub fn version_of(&self, channel: ChannelId) -> SignalVersion {
        if self.filters(channel) {
            self.version
        } else {
            SignalVersion::RAW
        }
    }

    /// Gain and offset from the values in `channel`'s tiles to physical ones.
    pub fn tile_scaling(&self, recording: &Recording, channel: ChannelId) -> (f64, f64) {
        let info = recording.channel(channel);
        match &self.filtering {
            Some(filtering) => filtering.tile_scaling(channel, info),
            None => info.tile_scaling(),
        }
    }

    /// `view` for the channels as recorded, and for the filtered ones.
    pub fn views(&self, view: &View) -> [View; 2] {
        let (filtered, raw) = view.channels.iter().partition(|&&c| self.filters(c));
        [(SignalVersion::RAW, raw), (self.version, filtered)].map(|(version, channels)| View {
            version,
            channels,
            ..view.clone()
        })
    }
}

/// What there is to draw of a view.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    /// The channels drawn as recorded.
    pub raw: Query,
    /// The filtered channels. Where these are loading, `faded` stands in.
    pub filtered: Query,
    /// The filtered channels as recorded, only where nothing filtered is there.
    pub faded: Query,
}

impl Picture {
    /// The tiles in `cache` for the channels and window of `view`, showing `signal`.
    pub fn of(recording: &Recording, view: &View, signal: &Signal, cache: &TileCache) -> Picture {
        if !signal.is_filtered() {
            return Picture {
                raw: query(recording, view, cache),
                ..Picture::default()
            };
        }
        let [raw, filtered] = signal.views(view);
        let mut picture = Picture {
            raw: query(recording, &raw, cache),
            filtered: query(recording, &filtered, cache),
            faded: Query::default(),
        };
        if !picture.filtered.loading.is_empty() {
            let recorded = View {
                version: SignalVersion::RAW,
                ..filtered
            };
            let recorded = query(recording, &recorded, cache);
            picture.faded = within(&recorded, &picture.filtered.loading);
        }
        picture
    }

    /// How many tiles it lacks, of those it wants to draw unfaded.
    pub fn missing(&self) -> usize {
        self.raw.missing.len() + self.filtered.missing.len()
    }

    /// The tiles drawn unfaded, whose channels are those of the signal's
    /// [`version_of`](Signal::version_of) the tile's version.
    pub fn drawn(&self) -> Cow<'_, Query> {
        if self.filtered.draw.is_empty() && self.filtered.missing.is_empty() {
            return Cow::Borrowed(&self.raw);
        }
        let mut all = self.raw.clone();
        all.draw.extend_from_slice(&self.filtered.draw);
        all.missing.extend_from_slice(&self.filtered.missing);
        all.loading.extend_from_slice(&self.filtered.loading);
        Cow::Owned(all)
    }

    /// The frame that shows `scene`, whose rows are for `signal`. Faded parts are centered on
    /// `mean`, the recorded signal's own.
    pub fn frame(
        &self,
        recording: &Recording,
        scene: &Scene,
        signal: &Signal,
        mean: impl Fn(ChannelId) -> f64,
    ) -> Frame {
        if !signal.is_filtered() {
            return Frame::new(recording, scene, &self.raw);
        }
        let mut raw = scene.clone();
        let mut filtered = scene.clone();
        raw.rows.retain(|row| !signal.filters(row.channel));
        filtered.rows.retain(|row| signal.filters(row.channel));
        let mut behind = filtered.clone();
        for row in &mut filtered.rows {
            row.offset_removed = signal.high_passed(row.channel);
        }
        for row in &mut behind.rows {
            row.baseline = mean(row.channel);
            row.color = faded(row.color, FADED);
        }
        let mut frame = Frame::new(recording, &raw, &self.raw);
        // Its loading parts are the faded signal's, which is hatched where it has nothing.
        let drawn = Query {
            draw: self.filtered.draw.clone(),
            ..Query::default()
        };
        for part in [
            Frame::new(recording, &filtered, &drawn),
            Frame::new(recording, &behind, &self.faded),
        ] {
            frame.draws.extend(part.draws);
            frame.hatches.extend(part.hatches);
        }
        frame
    }
}

/// What `query` draws, and has loading, within `parts`.
fn within(query: &Query, parts: &[Loading]) -> Query {
    let mut cut = Query::default();
    for part in parts {
        let overlap = |samples: &std::ops::Range<u64>| {
            let start = samples.start.max(part.samples.start);
            let end = samples.end.min(part.samples.end);
            (start < end).then_some(start..end)
        };
        for placed in &query.draw {
            if placed.tile.key().block == part.block
                && let Some(samples) = overlap(&placed.samples)
            {
                cut.draw.push(Placed {
                    samples,
                    ..placed.clone()
                });
            }
        }
        for loading in &query.loading {
            if loading.block == part.block
                && let Some(samples) = overlap(&loading.samples)
            {
                cut.loading.push(Loading {
                    samples,
                    ..loading.clone()
                });
            }
        }
    }
    cut
}
