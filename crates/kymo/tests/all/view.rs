//! The view state: defaults, every action, gestures, clamping and the tile request.

use std::ops::Range;

use kymo::action::{Action, Gesture};
use kymo::types;
use kymo::view::{
    Area, DEFAULT_ROWS, SCALE_STEP, SENSITIVITIES, ScaleGroup, Snap, UnitKey, ViewState,
    snap_sensitivity, snap_speed,
};
use kymo_core::testing::{NoReader, single_grid};
use kymo_core::tile::{Direction, prefetch, tiles_for_view};
use kymo_core::{
    Channel, ChannelId, ChannelKind, Grid, GridId, Header, Opened, Quantity, Recording, SampleType,
    Stream, StreamContent, Timebase, Unit,
};
use proptest::prelude::*;

use crate::common::{KINDS, i16_rows};

/// `eeg` EEG channels in µV at 1000 Hz, plus an EOG channel in mV and a stim channel at
/// 250 Hz, over `seconds`.
pub fn recording(eeg: u32, seconds: u64) -> Recording {
    recording_with(eeg, seconds, false)
}

/// As [`recording`], with streams if `streams`: the first half of the EEG channels (at
/// least one), an annotation stream, the other half (if any), then EOG and stim.
fn recording_with(eeg: u32, seconds: u64, streams: bool) -> Recording {
    let mut channels: Vec<Channel> = (0..eeg)
        .map(|c| {
            let mut ch = Channel::new(format!("EEG {c}"), GridId(0));
            ch.kind = ChannelKind::EEG;
            ch.unit = Unit {
                label: "uV".into(),
                to_si: Some(1e-6),
            };
            ch
        })
        .collect();
    let mut eog = Channel::new("EOG", GridId(1));
    eog.kind = ChannelKind::EOG;
    eog.unit = Unit {
        label: "mV".into(),
        to_si: Some(1e-3),
    };
    let mut stim = Channel::new("Status", GridId(1));
    stim.kind = ChannelKind::STIM;
    channels.extend([eog, stim]);
    let rate = |rate| Timebase::Regular { rate, start: 0.0 };
    let grids = vec![
        Grid::continuous(
            rate(1000.0),
            seconds * 1000,
            SampleType::I16,
            (0..eeg).map(ChannelId).collect(),
        )
        .unwrap(),
        Grid::continuous(
            rate(250.0),
            seconds * 250,
            SampleType::I16,
            vec![ChannelId(eeg), ChannelId(eeg + 1)],
        )
        .unwrap(),
    ];
    let opened = Opened {
        header: Header {
            format: "TEST",
            start_time: None,
            channels,
            grids,
            extra: vec![],
            bad_channels: Vec::new(),
            streams: if streams {
                eeg_streams(eeg)
            } else {
                Vec::new()
            },
            utc_offset: None,
        },
        annotations: vec![],
        warnings: vec![],
        sources: vec![],
        reader: Box::new(NoReader),
    };
    Recording::new(opened).unwrap().0
}

fn eeg_streams(eeg: u32) -> Vec<Stream> {
    let stream = |name: &str, content| Stream {
        id: 0,
        name: name.to_owned(),
        kind: String::new(),
        content,
    };
    let channels = |r: Range<u32>| StreamContent::Channels(r.map(ChannelId).collect());
    let half = eeg.div_ceil(2);
    let mut streams = vec![
        stream("EEG 1", channels(0..half)),
        stream("Markers", StreamContent::Annotations(3)),
    ];
    if half < eeg {
        streams.push(stream("EEG 2", channels(half..eeg)));
    }
    streams.push(stream("Body", channels(eeg..eeg + 2)));
    streams
}

/// Channels of types not in file order, without streams: stim, EEG, EOG, EEG, misc, EEG.
fn mixed_recording() -> Recording {
    recording_of(&[
        ChannelKind::STIM,
        ChannelKind::EEG,
        ChannelKind::EOG,
        ChannelKind::EEG,
        ChannelKind::MISC,
        ChannelKind::EEG,
    ])
}

/// A channel of each of `kinds`, in that order, without streams.
fn recording_of(kinds: &[ChannelKind]) -> Recording {
    let kinds: Vec<(ChannelKind, Unit)> = kinds
        .iter()
        .map(|kind| (kind.clone(), Unit::default()))
        .collect();
    recording_in(&kinds)
}

/// A channel of each of `kinds` in its unit, in that order, without streams.
fn recording_in(kinds: &[(ChannelKind, Unit)]) -> Recording {
    let channels = kinds
        .iter()
        .enumerate()
        .map(|(i, (kind, unit))| {
            let mut ch = Channel::new(format!("C{i}"), GridId(0));
            ch.kind = kind.clone();
            ch.unit = unit.clone();
            ch
        })
        .collect();
    let grid = Grid::continuous(
        Timebase::Regular {
            rate: 100.0,
            start: 0.0,
        },
        6000,
        SampleType::I16,
        (0..kinds.len() as u32).map(ChannelId).collect(),
    )
    .unwrap();
    let opened = Opened {
        header: Header {
            format: "TEST",
            start_time: None,
            channels,
            grids: vec![grid],
            extra: vec![],
            bad_channels: Vec::new(),
            streams: Vec::new(),
            utc_offset: None,
        },
        annotations: vec![],
        warnings: vec![],
        sources: vec![],
        reader: Box::new(NoReader),
    };
    Recording::new(opened).unwrap().0
}

/// 30 EEG channels (32 rows) over 10 minutes.
fn state() -> (Recording, ViewState) {
    let rec = recording(30, 600);
    let view = ViewState::new(&rec);
    (rec, view)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn assert_time(view: &ViewState, time: Range<f64>) {
    let shown = view.time();
    assert!(
        close(shown.start, time.start) && close(shown.end, time.end),
        "{shown:?} != {time:?}"
    );
}

fn act(view: &mut ViewState, action: Action) {
    assert!(view.apply(action), "{action:?}");
}

#[test]
fn starts_with_20_s_and_20_rows() {
    let (_, view) = state();
    assert_time(&view, 0.0..20.0);
    assert_eq!(view.rows(), DEFAULT_ROWS);
    assert_eq!(view.visible_rows(), 0..20);
    assert_eq!(view.bad_channels().count(), 0);
    // MNE's scalings for raw.plot.
    for (kind, amplitude) in [
        (ChannelKind::EEG, 20e-6),
        (ChannelKind::EOG, 150e-6),
        (ChannelKind::ECG, 5e-4),
        (ChannelKind::EMG, 1e-3),
        (ChannelKind::STIM, 1.0),
        (ChannelKind::MISC, 1.0),
        (ChannelKind::MAG, 1e-12),
        (ChannelKind::GRAD, 4e-11),
        (ChannelKind::REF_MEG, 1e-12),
        (ChannelKind::SEEG, 1e-4),
        (ChannelKind::ECOG, 1e-4),
        (ChannelKind::DBS, 1e-4),
        (ChannelKind::RESP, 1.0),
        (ChannelKind::BIO, 1e-6),
    ] {
        assert_eq!(view.amplitude(&kind), amplitude, "{kind:?}");
    }
}

#[test]
fn a_short_recording_shows_everything() {
    let rec = recording(1, 5);
    let view = ViewState::new(&rec);
    assert_time(&view, 0.0..5.0);
    assert_eq!(view.rows(), 3);
    assert_eq!(
        view.visible_channels(),
        [ChannelId(0), ChannelId(1), ChannelId(2)]
    );
}

#[test]
fn amplitudes_follow_each_channels_unit() {
    let (_, mut view) = state();
    assert!(close(view.channel_amplitude(ChannelId(0)), 20.0)); // µV
    assert!(close(view.channel_amplitude(ChannelId(30)), 0.15)); // mV
    assert!(close(view.channel_amplitude(ChannelId(31)), 1.0)); // no unit
    for _ in 0..4 {
        act(&mut view, Action::ScaleUp);
    }
    assert!(close(view.channel_amplitude(ChannelId(0)), 10.0));
    assert!(close(view.amplitude(&ChannelKind::EOG), 75e-6));
    act(&mut view, Action::ScaleDown);
    act(&mut view, Action::ScaleDown);
    assert!(close(
        view.channel_amplitude(ChannelId(0)),
        10.0 * 2f64.sqrt()
    ));
}

#[test]
fn pans_by_quarters_and_windows_within_the_recording() {
    let (_, mut view) = state();
    act(&mut view, Action::PanRight);
    assert_time(&view, 5.0..25.0);
    act(&mut view, Action::PageRight);
    assert_time(&view, 25.0..45.0);
    act(&mut view, Action::PanLeft);
    assert_time(&view, 20.0..40.0);
    act(&mut view, Action::PageLeft);
    act(&mut view, Action::PageLeft);
    assert_time(&view, 0.0..20.0);
    act(&mut view, Action::ToEnd);
    assert_time(&view, 580.0..600.0);
    act(&mut view, Action::PanRight);
    assert_time(&view, 580.0..600.0);
    act(&mut view, Action::PageLeft);
    act(&mut view, Action::ToStart);
    assert_time(&view, 0.0..20.0);
}

#[test]
fn zooms_from_the_start_down_to_ten_samples() {
    let (_, mut view) = state();
    act(&mut view, Action::PageRight);
    act(&mut view, Action::ZoomIn);
    assert_time(&view, 20.0..30.0);
    act(&mut view, Action::ZoomOut);
    act(&mut view, Action::ZoomOut);
    assert_time(&view, 20.0..60.0);
    act(&mut view, Action::ZoomIn);
    assert_time(&view, 20.0..40.0);
    for _ in 0..30 {
        act(&mut view, Action::ZoomIn);
    }
    // Ten samples of the 1000 Hz grid, the fastest.
    assert!(close(view.span(), 0.01), "{}", view.span());
    assert!(close(view.start(), 20.0));
    for _ in 0..30 {
        act(&mut view, Action::ZoomOut);
    }
    assert_time(&view, 0.0..600.0);
}

#[test]
fn zooming_in_and_out_returns_to_the_same_window() {
    let (_, mut view) = state();
    // At the start, where zooming around the center would drift later.
    for _ in 0..3 {
        act(&mut view, Action::ZoomOut);
        act(&mut view, Action::ZoomIn);
        act(&mut view, Action::ZoomIn);
        act(&mut view, Action::ZoomOut);
    }
    assert_time(&view, 0.0..20.0);
    view.pan(100.0);
    for _ in 0..3 {
        act(&mut view, Action::ZoomOut);
    }
    for _ in 0..3 {
        act(&mut view, Action::ZoomIn);
    }
    assert_time(&view, 100.0..120.0);
    // At the end, zooming out has to move the start back, and zooming in keeps it.
    act(&mut view, Action::ToEnd);
    act(&mut view, Action::ZoomOut);
    assert_time(&view, 560.0..600.0);
    act(&mut view, Action::ZoomIn);
    assert_time(&view, 560.0..580.0);
}

#[test]
fn default_window_keeps_the_start_and_fit_shows_everything() {
    let (_, mut view) = state();
    view.pan(100.0);
    act(&mut view, Action::ZoomOut);
    act(&mut view, Action::ZoomOut);
    assert_time(&view, 100.0..180.0);
    act(&mut view, Action::DefaultWindow);
    assert_time(&view, 100.0..120.0);
    act(&mut view, Action::Fit);
    assert_time(&view, 0.0..600.0);
    // From a wider window at the end: 20 s from its start.
    act(&mut view, Action::ToEnd);
    view.zoom(30.0, 1.0);
    assert_time(&view, 580.0..600.0);
    act(&mut view, Action::ZoomOut);
    assert_time(&view, 560.0..600.0);
    act(&mut view, Action::DefaultWindow);
    assert_time(&view, 560.0..580.0);
}

#[test]
fn steps_through_channels_within_the_list() {
    let (_, mut view) = state();
    act(&mut view, Action::ChannelUp);
    assert_eq!(view.top(), 0.0);
    act(&mut view, Action::ChannelDown);
    assert_eq!(view.visible_rows(), 1..21);
    act(&mut view, Action::ChannelPageDown);
    // 32 rows, 20 on screen: the last page starts at row 12.
    assert_eq!(view.top(), 12.0);
    act(&mut view, Action::ChannelDown);
    assert_eq!(view.top(), 12.0);
    act(&mut view, Action::ChannelPageUp);
    assert_eq!(view.top(), 0.0);
    act(&mut view, Action::LastChannels);
    assert_eq!(view.visible_rows(), 12..32);
    act(&mut view, Action::FirstChannels);
    assert_eq!(view.visible_rows(), 0..20);
}

#[test]
fn channel_steps_land_on_whole_rows_after_smooth_scrolling() {
    let (_, mut view) = state();
    let area = Area {
        width: 1000.0,
        height: 400.0,
    };
    // 20 rows in 400 points: 20 points per row; scroll 2.5 rows down.
    view.gesture(Gesture::ScrollRows { points: -50.0 }, area, None);
    assert!(close(view.top(), 2.5));
    assert_eq!(view.visible_rows(), 2..23);
    act(&mut view, Action::ChannelDown);
    assert_eq!(view.top(), 3.0);
    view.gesture(Gesture::ScrollRows { points: 10.0 }, area, None);
    act(&mut view, Action::ChannelUp);
    assert_eq!(view.top(), 2.0);
}

#[test]
fn changes_the_number_of_rows_between_one_and_all() {
    let (_, mut view) = state();
    act(&mut view, Action::MoreChannels);
    assert_eq!(view.rows(), 25);
    act(&mut view, Action::MoreChannels);
    assert_eq!(view.rows(), 31);
    act(&mut view, Action::MoreChannels);
    assert_eq!(view.rows(), 32);
    act(&mut view, Action::MoreChannels);
    assert_eq!(view.rows(), 32);
    for _ in 0..20 {
        act(&mut view, Action::FewerChannels);
    }
    assert_eq!(view.rows(), 1);
    act(&mut view, Action::MoreChannels);
    assert_eq!(view.rows(), 2);

    // Growing at the bottom moves the top up.
    view.set_rows(20);
    act(&mut view, Action::LastChannels);
    act(&mut view, Action::MoreChannels);
    assert_eq!(view.visible_rows(), 7..32);
}

#[test]
fn toggles_bad_channels() {
    let (_, mut view) = state();
    view.set_bad(ChannelId(2), true);
    assert_eq!(view.bad_channels().collect::<Vec<_>>(), [ChannelId(2)]);
    view.set_bad(ChannelId(2), false);
    assert!(!view.is_bad(ChannelId(2)));
    view.set_bad(ChannelId(99), true);
    assert_eq!(view.bad_channels().count(), 0, "not a channel");
}

fn ids(ids: &[u32]) -> Vec<ChannelId> {
    ids.iter().map(|&i| ChannelId(i)).collect()
}

#[test]
fn hidden_channels_lose_their_rows_and_the_top_channel_stays_first() {
    let (_, mut view) = state();
    view.set_top(5.0);
    view.set_shown(ChannelId(2), false);
    view.set_shown(ChannelId(7), false);
    assert!(!view.is_shown(ChannelId(2)) && view.is_shown(ChannelId(3)));
    assert_eq!(view.row_count(), 30);
    assert_eq!(view.row_of(ChannelId(2)), None);
    assert_eq!(view.row_of(ChannelId(8)), Some(6));
    // Channel 5 is still first, one row higher up.
    assert_eq!(view.top(), 4.0);
    assert_eq!(view.visible_channels()[..4], ids(&[5, 6, 8, 9]));
    assert_eq!(view.visible_rows(), 4..24);

    // Hiding the top channel makes the next shown one first.
    view.set_shown(ChannelId(5), false);
    assert_eq!(view.visible_channels()[..3], ids(&[6, 8, 9]));
    // Showing it again puts it back above, keeping channel 6 first.
    view.set_shown(ChannelId(5), true);
    view.set_shown(ChannelId(2), true);
    assert_eq!(view.visible_channels()[..2], ids(&[6, 8]));
    assert_eq!(view.top(), 6.0);
    // Unknown channels change nothing.
    view.set_shown(ChannelId(99), false);
    assert!(!view.is_shown(ChannelId(99)));
    assert_eq!(view.row_count(), 31);
}

#[test]
fn channels_open_by_type() {
    let rec = mixed_recording();
    let mut view = ViewState::new(&rec);
    // EEG, EOG, misc, stim, each in file order.
    assert_eq!(view.order(), ids(&[1, 3, 5, 2, 4, 0]));
    assert_eq!(view.visible_channels(), ids(&[1, 3, 5, 2, 4, 0]));
    assert_eq!(view.group_of(ChannelId(3)), (None, ChannelKind::EEG));

    // A type is shown and hidden as a whole.
    view.set_shown(ChannelId(3), false);
    assert_eq!(view.group_shown(None, &ChannelKind::EEG), (2, 3));
    view.set_group_shown(None, &ChannelKind::EEG, false);
    assert_eq!(view.group_shown(None, &ChannelKind::EEG), (0, 3));
    assert_eq!(view.visible_channels(), ids(&[2, 4, 0]));
    view.set_group_shown(None, &ChannelKind::EEG, true);
    assert_eq!(view.visible_channels(), ids(&[1, 3, 5, 2, 4, 0]));
}

/// EEG, MEG, EOG and ECG first, then the other types kymo knows, then the types it doesn't
/// in the order they first appear (in any case one type), then misc and stim.
#[test]
fn types_kymo_knows_come_first() {
    let named = ChannelKind::named;
    let rec = recording_of(&[
        named("Gaze"),
        ChannelKind::STIM,
        ChannelKind::EMG,
        named("Accelerometer"),
        ChannelKind::MISC,
        ChannelKind::ECG,
        named("GAZE"),
        named("Temperature"),
        ChannelKind::GRAD,
        ChannelKind::EOG,
        ChannelKind::EEG,
        ChannelKind::MAG,
    ]);
    let view = ViewState::new(&rec);
    assert_eq!(view.order(), ids(&[10, 11, 8, 9, 5, 2, 7, 0, 6, 3, 4, 1]));
    assert_eq!(view.group_of(ChannelId(6)), (None, named("gaze")));
    assert_eq!(view.group_shown(None, &named("Gaze")), (2, 2));
}

#[test]
fn channels_open_by_stream_and_type() {
    // Streams: 0 = EEG 0 to 2, 1 = annotations, 2 = EEG 3 to 5, 3 = EOG 6 and stim 7.
    let rec = recording_with(6, 60, true);
    let mut view = ViewState::new(&rec);
    assert_eq!(view.group_of(ChannelId(7)), (Some(3), ChannelKind::STIM));
    assert_eq!(view.order(), ids(&[0, 1, 2, 3, 4, 5, 6, 7]));

    // A hidden channel keeps its place.
    view.set_shown(ChannelId(4), false);
    assert_eq!(view.stream_shown(2), (2, 3));
    assert_eq!(view.stream_shown(1), (0, 0));
    assert_eq!(view.visible_channels(), ids(&[0, 1, 2, 3, 5, 6, 7]));
    assert_eq!(view.row_of(ChannelId(4)), None);
    assert_eq!(view.row_of(ChannelId(5)), Some(4));
    view.set_shown(ChannelId(4), true);

    // A stream's channels shown and hidden together.
    view.set_stream_shown(2, false);
    assert_eq!(view.stream_shown(2), (0, 3));
    assert_eq!(view.visible_channels(), ids(&[0, 1, 2, 6, 7]));
    view.set_stream_shown(2, true);
    assert_eq!(view.stream_shown(2), (3, 3));
    assert_eq!(view.row_count(), 8);
    view.set_stream_shown(1, false);
    assert_eq!(view.row_count(), 8);
}

#[test]
fn types_are_shown_and_hidden_together() {
    // 30 EEG channels, then EOG and stim.
    let (_, mut view) = state();
    assert_eq!(view.group_shown(None, &ChannelKind::EEG), (30, 30));
    assert_eq!(view.group_shown(None, &ChannelKind::EOG), (1, 1));
    assert_eq!(view.group_shown(None, &ChannelKind::ECG), (0, 0));
    view.set_shown(ChannelId(4), false);
    assert_eq!(view.group_shown(None, &ChannelKind::EEG), (29, 30));

    view.set_group_shown(None, &ChannelKind::EEG, false);
    assert_eq!(view.group_shown(None, &ChannelKind::EEG), (0, 30));
    assert_eq!(view.visible_channels(), ids(&[30, 31]));
    assert_eq!(view.rows(), 2);
    assert_eq!(view.top(), 0.0);

    // Nothing shown: no rows, and nothing breaks.
    view.set_group_shown(None, &ChannelKind::EOG, false);
    view.set_group_shown(None, &ChannelKind::STIM, false);
    assert_eq!(view.row_count(), 0);
    assert!(view.visible_channels().is_empty());
    assert_eq!(view.channel_at(10.0, 400.0), None);
    for action in Action::ALL {
        view.apply(action);
    }
    assert!(view.visible_channels().is_empty());

    // All back: the 20 rows chosen before, from the top.
    view.set_group_shown(None, &ChannelKind::EEG, true);
    assert_eq!(view.group_shown(None, &ChannelKind::EEG), (30, 30));
    assert_eq!(view.rows(), DEFAULT_ROWS);
    assert_eq!(view.visible_rows(), 0..20);
}

#[test]
fn the_chosen_number_of_rows_returns_with_hidden_channels() {
    let (_, mut view) = state();
    view.set_rows(10);
    view.set_group_shown(None, &ChannelKind::EEG, false);
    assert_eq!(view.rows(), 2);
    // More rows than there are channels keeps the choice.
    act(&mut view, Action::MoreChannels);
    assert_eq!(view.rows(), 2);
    view.set_group_shown(None, &ChannelKind::EEG, true);
    assert_eq!(view.rows(), 10);

    // Fewer rows than channels is a new choice.
    view.set_group_shown(None, &ChannelKind::EEG, false);
    act(&mut view, Action::FewerChannels);
    assert_eq!(view.rows(), 1);
    view.set_group_shown(None, &ChannelKind::EEG, true);
    assert_eq!(view.rows(), 1);
}

#[test]
fn scrolls_to_a_shown_channel() {
    let (_, mut view) = state();
    assert!(view.scroll_to(ChannelId(7)));
    assert_eq!(view.visible_channels()[0], ChannelId(7));
    // Near the end, as far as the rows allow.
    assert!(view.scroll_to(ChannelId(30)));
    assert_eq!(view.visible_rows(), 12..32);
    view.set_shown(ChannelId(3), false);
    assert!(!view.scroll_to(ChannelId(3)));
    assert!(!view.scroll_to(ChannelId(99)));
    assert!(view.scroll_to(ChannelId(4)));
    assert_eq!(view.top(), 3.0);
}

/// Revealing a channel scrolls only as far as it takes to show its whole row.
#[test]
fn reveals_a_channel_by_scrolling_as_little_as_needed() {
    let (_, mut view) = state();
    // 32 channels, 20 rows: on screen, nothing moves.
    assert!(view.reveal(ChannelId(19)));
    assert_eq!(view.top(), 0.0);
    // Below: the last row.
    assert!(view.reveal(ChannelId(25)));
    assert_eq!(view.visible_rows(), 6..26);
    // Above: the first row; partly on screen counts as off.
    view.set_top(4.5);
    assert!(view.reveal(ChannelId(4)));
    assert_eq!(view.top(), 4.0);
    view.set_shown(ChannelId(3), false);
    assert!(!view.reveal(ChannelId(3)));
    assert!(!view.reveal(ChannelId(99)));
}

#[test]
fn bad_channels_stay_bad_while_hidden() {
    let (_, mut view) = state();
    view.set_bad(ChannelId(1), true);
    view.set_shown(ChannelId(1), false);
    assert!(view.is_bad(ChannelId(1)));
    view.set_bad(ChannelId(1), false);
    view.set_shown(ChannelId(1), true);
    assert!(!view.is_bad(ChannelId(1)));
}

#[test]
fn the_default_window_can_be_set() {
    let rec = recording(4, 600);
    let mut view = ViewState::with_default_span(&rec, 7.5);
    assert_time(&view, 0.0..7.5);
    assert_eq!(view.default_span(), 7.5);
    view.pan(100.0);
    act(&mut view, Action::ZoomOut);
    // A new default leaves the window alone until Default Window.
    view.set_default_span(30.0);
    assert_time(&view, 100.0..115.0);
    act(&mut view, Action::DefaultWindow);
    assert_time(&view, 100.0..130.0);
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        view.set_default_span(bad);
        assert_eq!(view.default_span(), 30.0, "{bad}");
    }
    // Longer than the recording: all of it.
    let short = recording(1, 5);
    assert_time(&ViewState::with_default_span(&short, 60.0), 0.0..5.0);
    assert_time(&ViewState::with_default_span(&short, f64::NAN), 0.0..5.0);
}

#[test]
fn the_default_rows_can_be_set() {
    let rec = recording(30, 600);
    assert_eq!(ViewState::new(&rec).rows(), DEFAULT_ROWS);
    let view = ViewState::with_defaults(&rec, 20.0, 8);
    assert_eq!(view.rows(), 8);
    assert_eq!(view.visible_rows(), 0..8);
    assert_time(&view, 0.0..20.0);
    // At least one row; at most all of them.
    assert_eq!(ViewState::with_defaults(&rec, 20.0, 0).rows(), 1);
    let all = ViewState::with_defaults(&rec, 20.0, 100);
    assert_eq!(all.rows(), all.row_count());
}

#[test]
fn leaves_other_actions_to_the_app() {
    let (_, mut view) = state();
    for action in [
        Action::Open,
        Action::Close,
        Action::Quit,
        Action::Settings,
        Action::Shortcuts,
        Action::About,
        Action::CheckForUpdates,
    ] {
        assert!(!view.apply(action), "{action:?}");
    }
    assert_time(&view, 0.0..20.0);
}

#[test]
fn dragging_moves_the_traces_with_the_pointer() {
    let (_, mut view) = state();
    view.pan(100.0);
    let area = Area {
        width: 1000.0,
        height: 400.0,
    };
    // Dragging right by a quarter of the width shows a quarter window earlier.
    view.gesture(Gesture::Pan { points: 250.0 }, area, None);
    assert_time(&view, 95.0..115.0);
    let t = view.time_at(300.0, area.width);
    view.pan_points(-120.0, area.width);
    assert!(close(view.x_at(t, area.width), 180.0));
}

#[test]
fn pinching_zooms_around_the_pointer() {
    let (_, mut view) = state();
    view.pan(100.0);
    let area = Area {
        width: 1000.0,
        height: 400.0,
    };
    let x = 800.0;
    let t = view.time_at(x, area.width);
    view.gesture(Gesture::Zoom { factor: 1.7 }, area, Some(x));
    assert!(close(view.time_at(x, area.width), t));
    assert!(close(view.span(), 20.0 / 1.7));
    view.gesture(Gesture::Scale { factor: 2.0 }, area, Some(x));
    assert!(close(view.amplitude(&ChannelKind::EEG), 10e-6));
}

#[test]
fn converts_between_points_time_and_rows() {
    let (_, mut view) = state();
    view.pan(50.0);
    assert!(close(view.time_at(0.0, 800.0), 50.0));
    assert!(close(view.time_at(800.0, 800.0), 70.0));
    assert!(close(view.x_at(60.0, 800.0), 400.0));
    assert!(close(view.row_at(30.0, 400.0), 1.5));
    assert!(close(view.y_of_row(3.0, 400.0), 60.0));
    assert_eq!(view.channel_at(-1.0, 400.0), None);
    view.set_rows(32);
    assert_eq!(view.channel_at(399.0, 400.0), Some(ChannelId(31)));
}

#[test]
fn requests_tiles_once_per_change_with_newer_generations() {
    let (rec, mut view) = state();
    let (first, keys) = view.request(&rec, 2000, usize::MAX).unwrap();
    let screen = tiles_for_view(&rec, &view.tile_view(2000));
    assert!(!screen.is_empty());
    assert_eq!(
        keys,
        prefetch(&rec, &view.tile_view(2000), Direction::Forward, usize::MAX)
    );
    assert!(view.request(&rec, 2000, usize::MAX).is_none());

    // Panning back looks further back.
    view.pan(100.0);
    view.request(&rec, 2000, usize::MAX).unwrap();
    act(&mut view, Action::PanLeft);
    let (second, keys) = view.request(&rec, 2000, usize::MAX).unwrap();
    assert!(second > first + 1);
    assert_eq!(
        keys,
        prefetch(&rec, &view.tile_view(2000), Direction::Backward, usize::MAX)
    );

    // A wider area or other channels are a new request too.
    assert!(view.request(&rec, 2400, usize::MAX).is_some());
    act(&mut view, Action::ChannelDown);
    assert!(view.request(&rec, 2400, usize::MAX).is_some());
    assert_eq!(
        view.tile_view(2400).channels,
        (1..21).map(ChannelId).collect::<Vec<_>>()
    );
}

#[derive(Clone, Debug)]
enum Step {
    Act(Action),
    Gesture(Gesture, Option<f64>),
    Pan(f64),
    Zoom(f64, f64),
    Rows(usize),
    Show(u32, bool),
    ShowGroup(Option<usize>, ChannelKind, bool),
    ScrollTo(u32),
    /// Gives the channels a type (stim refused); a custom name is one no file has.
    Retype(Vec<u32>, ChannelKind),
    FromFile(Vec<u32>),
}

fn steps() -> impl Strategy<Value = Step> {
    let factor = prop_oneof![
        0.01f64..100.0,
        Just(0.0),
        Just(f64::INFINITY),
        Just(f64::NAN)
    ];
    let points = prop_oneof![-5000.0f64..5000.0, Just(f64::NAN)];
    prop_oneof![
        proptest::sample::select(Action::ALL.to_vec()).prop_map(Step::Act),
        (points.clone(), proptest::option::of(-100.0f64..1100.0))
            .prop_map(|(points, x)| Step::Gesture(Gesture::Pan { points }, x)),
        points.prop_map(|points| Step::Gesture(Gesture::ScrollRows { points }, None)),
        (factor.clone(), proptest::option::of(-100.0f64..1100.0))
            .prop_map(|(factor, x)| Step::Gesture(Gesture::Zoom { factor }, x)),
        factor
            .clone()
            .prop_map(|factor| Step::Gesture(Gesture::Scale { factor }, None)),
        (-1000.0f64..1000.0).prop_map(Step::Pan),
        (factor, -1.0f64..2.0).prop_map(|(f, a)| Step::Zoom(f, a)),
        (0usize..50).prop_map(Step::Rows),
        (0u32..45, any::<bool>()).prop_map(|(c, on)| Step::Show(c, on)),
        (proptest::option::of(0usize..5), kinds(), any::<bool>())
            .prop_map(|(s, k, on)| Step::ShowGroup(s, k, on)),
        (0u32..45).prop_map(Step::ScrollTo),
        (
            proptest::collection::vec(0u32..45, 0..6),
            prop_oneof![kinds(), Just(ChannelKind::named("Pulse"))]
        )
            .prop_map(|(cs, k)| Step::Retype(cs, k)),
        proptest::collection::vec(0u32..45, 0..6).prop_map(Step::FromFile),
    ]
}

/// The recordings' types, and one they don't have.
fn kinds() -> impl Strategy<Value = ChannelKind> + Clone {
    proptest::sample::select(vec![
        ChannelKind::EEG,
        ChannelKind::EOG,
        ChannelKind::STIM,
        ChannelKind::ECG,
    ])
}

/// The stream of each channel of `rec` (all `None` without streams).
fn streams_of(rec: &Recording) -> Vec<Option<usize>> {
    let mut of = vec![None; rec.channels().len()];
    for (s, stream) in rec.streams().iter().enumerate() {
        if let StreamContent::Channels(channels) = &stream.content {
            for c in channels {
                of[c.0 as usize] = Some(s);
            }
        }
    }
    of
}

proptest! {
    #[test]
    fn always_stays_inside_the_recording(
        shape in (1u32..40, 1u64..700, any::<bool>()),
        steps in proptest::collection::vec(steps(), 1..40),
    ) {
        let rec = recording_with(shape.0, shape.1, shape.2);
        let mut view = ViewState::new(&rec);
        let area = Area { width: 1000.0, height: 400.0 };
        let duration = rec.duration();
        let channels = rec.channels().len();
        let of = streams_of(&rec);
        let file_kinds: Vec<ChannelKind> = rec.channels().iter().map(|c| c.kind.clone()).collect();
        // Each channel's type as the steps gave it.
        let mut kinds = file_kinds.clone();
        // The order by definition: the streams in file order, each by type, the types kymo
        // doesn't know by their first channel in the file, a type's channels in file order.
        let sorted = |kinds: &[ChannelKind]| {
            let mut first_seen = std::collections::HashMap::new();
            for (c, kind) in kinds.iter().enumerate() {
                first_seen.entry(kind.clone()).or_insert(c);
            }
            let mut order: Vec<ChannelId> = (0..channels as u32).map(ChannelId).collect();
            order.sort_by_key(|&c| (of[c.0 as usize], types::rank(&kinds[c.0 as usize], &first_seen), c));
            order
        };
        for step in steps {
            match step {
                Step::Act(action) => {
                    view.apply(action);
                }
                Step::Gesture(gesture, x) => view.gesture(gesture, area, x),
                Step::Pan(seconds) => view.pan(seconds),
                Step::Zoom(factor, anchor) => view.zoom(factor, anchor),
                Step::Rows(n) => view.set_rows(n),
                Step::Show(c, on) => view.set_shown(ChannelId(c), on),
                Step::Retype(cs, kind) => {
                    let ids: Vec<ChannelId> = cs.iter().map(|&c| ChannelId(c)).collect();
                    let before = view.kinds_revision();
                    let mut changed = false;
                    if !kind.is_stim() {
                        for &c in &cs {
                            if let Some(k) = kinds.get_mut(c as usize) && *k != kind {
                                *k = kind.clone();
                                changed = true;
                            }
                        }
                    }
                    prop_assert_eq!(view.set_kind(&ids, &kind), changed);
                    prop_assert_eq!(view.kinds_revision() != before, changed);
                }
                Step::FromFile(cs) => {
                    let ids: Vec<ChannelId> = cs.iter().map(|&c| ChannelId(c)).collect();
                    let mut changed = false;
                    for &c in &cs {
                        if let Some(k) = kinds.get_mut(c as usize) && *k != file_kinds[c as usize] {
                            *k = file_kinds[c as usize].clone();
                            changed = true;
                        }
                    }
                    prop_assert_eq!(view.kinds_from_file(&ids), changed);
                }
                Step::ShowGroup(s, kind, on) => {
                    let group = |c: ChannelId| (of[c.0 as usize], kinds[c.0 as usize].clone());
                    let shown_before: Vec<bool> = (0..channels as u32).map(|c| view.is_shown(ChannelId(c))).collect();
                    view.set_group_shown(s, &kind, on);
                    for c in 0..channels as u32 {
                        let expected = if group(ChannelId(c)) == (s, kind.clone()) { on } else { shown_before[c as usize] };
                        prop_assert_eq!(view.is_shown(ChannelId(c)), expected);
                    }
                    let all = (0..channels as u32).filter(|&c| group(ChannelId(c)) == (s, kind.clone())).count();
                    prop_assert_eq!(view.group_shown(s, &kind), (if on { all } else { 0 }, all));
                }
                Step::ScrollTo(c) => {
                    let shown = view.is_shown(ChannelId(c));
                    prop_assert_eq!(view.scroll_to(ChannelId(c)), shown);
                    if shown {
                        let first = view.visible_channels()[0];
                        prop_assert!(first == ChannelId(c) || view.visible_rows().end == view.row_count());
                    }
                }
            }
            prop_assert_eq!(view.order(), &sorted(&kinds)[..]);
            for c in 0..channels {
                let id = ChannelId(c as u32);
                prop_assert_eq!(view.kind_of(id), &kinds[c]);
                prop_assert_eq!(view.group_of(id), (of[c], kinds[c].clone()));
                prop_assert_eq!(view.retyped(id), kinds[c] != file_kinds[c]);
            }
            // The rows are the shown channels in that order.
            let shown: Vec<_> = view.order().iter().copied().filter(|&c| view.is_shown(c)).collect();
            prop_assert_eq!(view.row_count(), shown.len());
            prop_assert_eq!(view.visible_channels(), &shown[view.visible_rows()]);
            for c in 0..channels as u32 {
                prop_assert_eq!(view.row_of(ChannelId(c)), shown.iter().position(|&x| x == ChannelId(c)));
            }
            let rows = shown.len();
            let time = view.time();
            prop_assert!(time.start >= 0.0 && time.end <= duration * (1.0 + 1e-12), "{time:?}");
            prop_assert!(view.span() >= (0.01f64).min(duration) * (1.0 - 1e-12), "{}", view.span());
            prop_assert!((1..=rows.max(1)).contains(&view.rows()));
            prop_assert!(view.top() >= 0.0 && view.top() + view.rows().min(rows) as f64 <= rows as f64);
            // Every row on screen is filled while there are enough (one more is partly
            // visible while scrolling).
            prop_assert!(view.visible_rows().len() >= view.rows().min(rows));
            prop_assert!(view.visible_rows().end <= rows);
            for kind in [ChannelKind::EEG, ChannelKind::STIM] {
                let a = view.amplitude(&kind);
                prop_assert!(a.is_finite() && a > 0.0);
            }
        }
    }

    #[test]
    fn zooming_keeps_the_time_under_the_pointer(
        start in 100.0f64..400.0,
        factor in 0.2f64..20.0,
        x in 0.0f64..1000.0,
    ) {
        let (_, mut view) = state();
        view.pan(start);
        let area = Area { width: 1000.0, height: 400.0 };
        let t = view.time_at(x, area.width);
        view.gesture(Gesture::Zoom { factor }, area, Some(x));
        prop_assert!(close(view.time_at(x, area.width), t), "{} != {t}", view.time_at(x, area.width));
        prop_assert!(close(view.span(), 20.0 / factor));
    }
}

#[test]
fn mean_windows_follow_the_view_where_centered_on_it() {
    let (rec, mut view) = state();
    // Each visible channel but stim ones, top to bottom: over the samples in view of its own
    // grid where it removes the offset, else over all of them once `whole` (until
    // then, over the samples in view too).
    let expected = |view: &ViewState, whole: bool| -> Vec<(ChannelId, Range<u64>)> {
        view.visible_channels()
            .iter()
            .filter(|&&c| rec.channel(c).kind != ChannelKind::STIM)
            .map(|&c| {
                let grid = rec.grid(rec.channel(c).grid);
                if whole && !view.removes_offset(c) {
                    return (c, 0..grid.len());
                }
                let t = view.time();
                let first = (t.start * grid.rate()).floor() as u64;
                let end = ((t.end * grid.rate()).ceil() as u64).min(grid.len());
                (c, first..end)
            })
            .collect()
    };
    // On from the start.
    let windows = view.mean_request(&rec, true).unwrap();
    assert_eq!(windows, expected(&view, true));
    assert_eq!(view.mean_windows(), windows);
    // Unchanged: nothing new.
    assert_eq!(view.mean_request(&rec, true), None);
    // Panned: the new windows.
    view.pan(1.25);
    assert_eq!(
        view.mean_request(&rec, true).unwrap(),
        expected(&view, true)
    );
    // Scrolled to the last rows, where the 250 Hz grid's channels are.
    act(&mut view, Action::LastChannels);
    let windows = view.mean_request(&rec, true).unwrap();
    assert_eq!(windows, expected(&view, true));
    assert_eq!(rec.channel(windows.last().unwrap().0).grid, GridId(1));
    // Status is on screen, but keeps a baseline of 0.
    let status = *view.visible_channels().last().unwrap();
    assert_eq!(rec.channel(status).kind, ChannelKind::STIM);
    assert!(windows.iter().all(|&(c, _)| c != status));
    assert_eq!(windows.len(), view.visible_channels().len() - 1);
    assert!(!view.removes_offset(status));
    // EOG unticked: its channel is centered on the whole recording, and stays so as the
    // view moves.
    let mut types = view.type_settings().clone();
    types.set_remove_offset(&ChannelKind::EOG, false);
    view.set_type_settings(types);
    let windows = view.mean_request(&rec, true).unwrap();
    assert_eq!(windows, expected(&view, true));
    let eog: Vec<_> = windows
        .iter()
        .filter(|&&(c, _)| rec.channel(c).kind == ChannelKind::EOG)
        .collect();
    assert!(!eog.is_empty());
    for &&(c, ref range) in &eog {
        assert_eq!(*range, 0..rec.grid(rec.channel(c).grid).len());
    }
    // Before the build has ended, over the window instead.
    assert_eq!(
        view.mean_request(&rec, false).unwrap(),
        expected(&view, false)
    );
    // No type removing the offset: every channel on the whole recording, the same however
    // the view moves.
    let defaults = view.type_settings().clone();
    let mut none = defaults.clone();
    for c in rec.channels() {
        none.set_remove_offset(&c.kind, false);
    }
    view.set_type_settings(none);
    let windows = view.mean_request(&rec, true).unwrap();
    assert!(
        windows
            .iter()
            .all(|(c, range)| *range == (0..rec.grid(rec.channel(*c).grid).len()))
    );
    view.pan(2.0);
    assert_eq!(view.mean_request(&rec, true), None);
    // Back to the defaults: asked for afresh.
    view.set_type_settings(defaults);
    assert_eq!(
        view.mean_request(&rec, true).unwrap(),
        expected(&view, true)
    );
}

#[test]
fn set_amplitudes_takes_only_positive_finite_ones() {
    let rec = recording(4, 60);
    let mut view = ViewState::new(&rec);
    let before = KINDS.map(|k| view.amplitude(&k));
    let volts = || UnitKey::Quantity(Quantity::Voltage);
    let amplitudes = [
        (ChannelKind::EEG, 0.0),
        (ChannelKind::EOG, -1.0),
        (ChannelKind::ECG, f64::NAN),
        (ChannelKind::EMG, f64::INFINITY),
        (ChannelKind::SEEG, 3e-6),
    ]
    .map(|(kind, amplitude)| (ScaleGroup::Shared(kind, volts()), amplitude));
    view.set_amplitudes(amplitudes.into_iter().collect(), true);
    for (i, kind) in KINDS.into_iter().enumerate() {
        let want = if kind == ChannelKind::SEEG {
            3e-6
        } else {
            before[i]
        };
        assert_eq!(view.amplitude(&kind), want, "{kind:?}");
    }
    // Scaled up or down first, a fitted amplitude is still the one given.
    view.apply(Action::ScaleUp);
    let fitted = [(ScaleGroup::Shared(ChannelKind::EEG, volts()), 4e-6)];
    view.set_amplitudes(fitted.into_iter().collect(), true);
    assert!((view.amplitude(&ChannelKind::EEG) - 4e-6).abs() < 1e-18);
}

#[test]
fn channels_the_file_marks_bad_start_out_bad() {
    // A FIFF file with two bad channels: MEG 0113 and EEG 003.
    let file = kymo_testgen::TempFile::preset("fif-float32-meg");
    let rec = Recording::new(kymo_core::open(file.path()).unwrap())
        .unwrap()
        .0;
    let mut view = ViewState::new(&rec);
    assert_eq!(
        view.bad_channels().collect::<Vec<_>>(),
        [ChannelId(2), ChannelId(6)]
    );
    // They are marked good like any other.
    view.set_bad(ChannelId(2), false);
    assert_eq!(view.bad_channels().collect::<Vec<_>>(), [ChannelId(6)]);
}

/// The amplitude of each channel of `view`, in its own unit.
fn amplitudes(rec: &Recording, view: &ViewState) -> Vec<f64> {
    (0..rec.channels().len() as u32)
        .map(|c| view.channel_amplitude(ChannelId(c)))
        .collect()
}

#[test]
fn a_channel_scaled_alone_leaves_its_group() {
    let (rec, mut view) = state();
    let before = amplitudes(&rec, &view);
    let eeg = ScaleGroup::Shared(ChannelKind::EEG, UnitKey::Quantity(Quantity::Voltage));
    view.scale_channels(&[ChannelId(3)], 2.0);
    // Taller by 2, a group of its own; every other channel as it was.
    assert!(close(view.channel_amplitude(ChannelId(3)), 10.0));
    assert_eq!(
        view.scale_group(ChannelId(3)),
        ScaleGroup::Channel(ChannelId(3))
    );
    assert!(view.scaled_alone(ChannelId(3)));
    let after = amplitudes(&rec, &view);
    for c in (0..before.len()).filter(|&c| c != 3) {
        assert_eq!(after[c], before[c], "channel {c}");
    }
    assert_eq!(view.scale_group(ChannelId(4)), eeg);
    // Scaling all scales it too, keeping its ratio; scaling it again starts where it is.
    act(&mut view, Action::ScaleUp);
    let ratio = view.channel_amplitude(ChannelId(3)) / view.channel_amplitude(ChannelId(4));
    assert!(close(ratio, 0.5));
    view.scale_channels(&[ChannelId(3)], 0.5);
    assert!(close(
        view.channel_amplitude(ChannelId(3)),
        view.channel_amplitude(ChannelId(4))
    ));
    assert!(view.scaled_alone(ChannelId(3)));
    // Fitting its group leaves it alone; fitting it changes only it.
    view.set_amplitudes([(eeg.clone(), 40e-6)].into_iter().collect(), true);
    assert!(close(view.channel_amplitude(ChannelId(4)), 40.0));
    assert!(!close(view.channel_amplitude(ChannelId(3)), 40.0));
    view.set_amplitudes(
        [(ScaleGroup::Channel(ChannelId(3)), 5e-6)]
            .into_iter()
            .collect(),
        true,
    );
    assert!(close(view.channel_amplitude(ChannelId(3)), 5.0));
    assert!(close(view.channel_amplitude(ChannelId(4)), 40.0));
    // Back to its group's amplitude, whatever it was.
    view.rejoin(&[ChannelId(3)]);
    assert!(!view.scaled_alone(ChannelId(3)));
    assert_eq!(view.scale_group(ChannelId(3)), eeg);
    assert!(close(view.channel_amplitude(ChannelId(3)), 40.0));
    // Default Scale returns every channel.
    view.scale_channels(&[ChannelId(0), ChannelId(30)], 3.0);
    act(&mut view, Action::DefaultScale);
    assert_eq!(amplitudes(&rec, &view), before);
    assert!(!view.scaled_alone(ChannelId(0)) && !view.scaled_alone(ChannelId(30)));
    // Factors that aren't positive and finite do nothing.
    for factor in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        view.scale_channels(&[ChannelId(1)], factor);
        assert!(!view.scaled_alone(ChannelId(1)), "{factor}");
    }
    assert_eq!(amplitudes(&rec, &view), before);
}

#[test]
fn the_selection_scales_together() {
    let (rec, mut view) = state();
    view.scale_channels(&[ChannelId(1)], 2.0);
    view.select(ChannelId(1));
    view.toggle_selected(ChannelId(2));
    view.toggle_selected(ChannelId(30));
    // Over a selected channel, the selection; over another, that channel alone.
    assert_eq!(view.scale_targets(ChannelId(2)), ids(&[1, 2, 30]));
    assert_eq!(view.scale_targets(ChannelId(5)), ids(&[5]));
    let before = amplitudes(&rec, &view);
    for _ in 0..4 {
        act(&mut view, Action::ScaleSelectedUp);
    }
    let after = amplitudes(&rec, &view);
    for (c, (a, b)) in after.iter().zip(&before).enumerate() {
        let want = if [1, 2, 30].contains(&c) { b / 2.0 } else { *b };
        assert!(close(*a, want), "channel {c}: {a} != {want}");
    }
    act(&mut view, Action::ScaleSelectedDown);
    assert!(close(
        view.channel_amplitude(ChannelId(2)),
        before[2] / 2.0 * types_step()
    ));
    // Without a selection nothing scales.
    view.clear_selection();
    let now = amplitudes(&rec, &view);
    act(&mut view, Action::ScaleSelectedUp);
    assert_eq!(amplitudes(&rec, &view), now);
}

fn types_step() -> f64 {
    kymo::view::SCALE_STEP
}

#[test]
fn a_channel_keeps_its_scale_through_type_changes() {
    let rec = mixed_recording();
    let mut view = ViewState::new(&rec);
    let eeg = ScaleGroup::Shared(ChannelKind::EEG, UnitKey::Label(String::new()));
    // C1 (EEG) alone, then made EOG: still alone, at its own amplitude.
    view.scale_channels(&[ChannelId(1)], 2.0);
    let own = view.channel_amplitude(ChannelId(1));
    assert!(view.set_kind(&[ChannelId(1)], &ChannelKind::EOG));
    assert_eq!(view.channel_amplitude(ChannelId(1)), own);
    assert!(view.scaled_alone(ChannelId(1)));
    // Rejoining joins its new type's group.
    view.rejoin(&[ChannelId(1)]);
    assert_eq!(
        view.channel_amplitude(ChannelId(1)),
        view.channel_amplitude(ChannelId(2))
    );
    // A misc channel is scaled on its own anyway: scaling changes its amplitude without a
    // mark, and rejoining keeps it.
    view.scale_channels(&[ChannelId(4)], 4.0);
    assert!(!view.scaled_alone(ChannelId(4)));
    let misc = view.channel_amplitude(ChannelId(4));
    assert!(close(misc, 0.25));
    // Its type shared, the hand scaling marks it and keeps it apart.
    let mut types = types::TypeSettings::default();
    types.set_own_scale(&ChannelKind::MISC, false);
    view.set_type_settings(types);
    assert!(view.scaled_alone(ChannelId(4)));
    assert_eq!(view.channel_amplitude(ChannelId(4)), misc);
    assert_eq!(view.scale_group(ChannelId(3)), eeg);
    view.set_type_settings(types::TypeSettings::default());
    view.rejoin(&[ChannelId(4)]);
    assert_eq!(view.channel_amplitude(ChannelId(4)), misc);
}

#[test]
fn scrolling_the_rows_adds_up_to_whole_rows() {
    let (_, mut view) = state();
    let area = Area {
        width: 1000.0,
        height: 400.0,
    };
    let rows = |view: &mut ViewState, factor| view.gesture(Gesture::Rows { factor }, area, None);
    rows(&mut view, 2.0);
    assert_eq!(view.rows(), 10);
    rows(&mut view, 0.5);
    assert_eq!(view.rows(), 20);
    // Small steps that each round to the same row still add up.
    for _ in 0..40 {
        rows(&mut view, 1.01);
    }
    let want = (20.0 / 1.01f64.powi(40)).round() as usize;
    assert!(view.rows().abs_diff(want) <= 1, "{} vs {want}", view.rows());
    // From one row to all of them, and back.
    rows(&mut view, 1000.0);
    assert_eq!(view.rows(), 1);
    rows(&mut view, 0.001);
    assert_eq!(view.rows(), 32);
    for factor in [0.0, -2.0, f64::NAN, f64::INFINITY] {
        rows(&mut view, factor);
        assert_eq!(view.rows(), 32, "{factor}");
    }
    // The channel gesture needs the viewer's pointer: alone it changes nothing.
    let before = view.channel_amplitude(ChannelId(0));
    view.gesture(Gesture::ScaleChannel { factor: 2.0 }, area, Some(10.0));
    assert_eq!(view.channel_amplitude(ChannelId(0)), before);
}

#[derive(Clone, Debug)]
enum ScaleStep {
    All(f64),
    Channels(Vec<u32>, f64),
    Selected(Vec<u32>, bool),
    Rejoin(Vec<u32>),
    Retype(u32, ChannelKind),
    Default,
}

fn scale_steps() -> impl Strategy<Value = ScaleStep> {
    let factor = 0.1f64..10.0;
    let some = || proptest::collection::vec(0u32..6, 0..4);
    prop_oneof![
        factor.clone().prop_map(ScaleStep::All),
        (some(), factor).prop_map(|(cs, f)| ScaleStep::Channels(cs, f)),
        (some(), any::<bool>()).prop_map(|(cs, up)| ScaleStep::Selected(cs, up)),
        some().prop_map(ScaleStep::Rejoin),
        (
            0u32..6,
            proptest::sample::select(vec![
                ChannelKind::EEG,
                ChannelKind::EOG,
                ChannelKind::MISC,
                ChannelKind::named("Pulse"),
            ])
        )
            .prop_map(|(c, k)| ScaleStep::Retype(c, k)),
        Just(ScaleStep::Default),
    ]
}

proptest! {
    /// Every channel's amplitude by definition: its type's default times the factor on all,
    /// unless it was scaled on its own (or its type scales each channel on its own and it
    /// was), then the amplitude it was given times that factor.
    #[test]
    fn amplitudes_follow_their_definition(
        steps in proptest::collection::vec(scale_steps(), 1..30),
    ) {
        let rec = mixed_recording();
        let mut view = ViewState::new(&rec);
        let n = rec.channels().len();
        let defaults = types::TypeSettings::default();
        let mut kinds: Vec<ChannelKind> = rec.channels().iter().map(|c| c.kind.clone()).collect();
        let mut scale = 1.0;
        let mut alone = vec![false; n];
        let mut own: Vec<Option<f64>> = vec![None; n];
        // A channel's default amplitude as its type now gives it.
        let default = |kinds: &[ChannelKind], c: usize| {
            let mut fresh = ViewState::new(&rec);
            fresh.set_kind(&[ChannelId(c as u32)], &kinds[c]);
            fresh.channel_amplitude(ChannelId(c as u32))
        };
        for step in steps {
            let base = |c: usize, kinds: &[ChannelKind], alone: &[bool], own: &[Option<f64>]| {
                if alone[c] || defaults.own_scale(&kinds[c]) {
                    own[c].unwrap_or_else(|| default(kinds, c))
                } else {
                    default(kinds, c)
                }
            };
            match step {
                ScaleStep::All(f) => {
                    view.apply(if f > 1.0 { Action::ScaleUp } else { Action::ScaleDown });
                    scale /= if f > 1.0 { kymo::view::SCALE_STEP } else { 1.0 / kymo::view::SCALE_STEP };
                }
                ScaleStep::Channels(cs, f) => {
                    let ids: Vec<ChannelId> = cs.iter().map(|&c| ChannelId(c)).collect();
                    view.scale_channels(&ids, f);
                    for c in cs {
                        let c = c as usize;
                        own[c] = Some(base(c, &kinds, &alone, &own) / f);
                        alone[c] = true;
                    }
                }
                ScaleStep::Selected(cs, up) => {
                    view.clear_selection();
                    for &c in &cs {
                        if !view.is_selected(ChannelId(c)) {
                            view.toggle_selected(ChannelId(c));
                        }
                    }
                    view.apply(if up { Action::ScaleSelectedUp } else { Action::ScaleSelectedDown });
                    let f = if up { kymo::view::SCALE_STEP } else { 1.0 / kymo::view::SCALE_STEP };
                    let mut cs = cs;
                    cs.sort_unstable();
                    cs.dedup();
                    for c in cs {
                        let c = c as usize;
                        own[c] = Some(base(c, &kinds, &alone, &own) / f);
                        alone[c] = true;
                    }
                }
                ScaleStep::Rejoin(cs) => {
                    let ids: Vec<ChannelId> = cs.iter().map(|&c| ChannelId(c)).collect();
                    view.rejoin(&ids);
                    for c in cs {
                        let c = c as usize;
                        if alone[c] && !defaults.own_scale(&kinds[c]) {
                            own[c] = None;
                        }
                        alone[c] = false;
                    }
                }
                ScaleStep::Retype(c, kind) => {
                    if view.set_kind(&[ChannelId(c)], &kind) {
                        kinds[c as usize] = kind;
                    }
                }
                ScaleStep::Default => {
                    view.apply(Action::DefaultScale);
                    scale = 1.0;
                    alone = vec![false; n];
                    own = vec![None; n];
                }
            }
            for c in 0..n {
                let want = base(c, &kinds, &alone, &own) * scale;
                let got = view.channel_amplitude(ChannelId(c as u32));
                prop_assert!(close(got, want), "channel {}: {} != {}", c, got, want);
                prop_assert_eq!(
                    view.scaled_alone(ChannelId(c as u32)),
                    alone[c] && !defaults.own_scale(&kinds[c])
                );
            }
        }
    }
}

#[test]
fn pans_and_scrolls_say_what_the_edges_stopped() {
    let (_, mut view) = state();
    // 20 s on 1000 points: 50 points a second. Nothing stops a pan within the recording.
    assert_eq!(view.pan_points(-250.0, 1000.0), 0.0);
    assert_time(&view, 5.0..25.0);
    // 5 s back to the start, the rest of 400 points stopped.
    assert!(close(view.pan_points(400.0, 1000.0), 150.0));
    assert_time(&view, 0.0..20.0);
    // At the end likewise, in the other direction.
    view.pan(1e9);
    assert!(close(view.pan_points(-100.0, 1000.0), -100.0));
    assert_time(&view, 580.0..600.0);

    // 20 rows on 400 points: 20 points a row; 32 rows, so 12 to scroll.
    assert_eq!(view.scroll_points(-40.0, 400.0), 0.0);
    assert!(close(view.top(), 2.0));
    assert!(close(view.scroll_points(100.0, 400.0), 60.0));
    assert_eq!(view.top(), 0.0);
    assert!(close(view.scroll_points(-300.0, 400.0), -60.0));
    assert!(close(view.top(), 12.0));
}

#[test]
fn overscroll_moves_what_is_drawn_not_what_is_shown() {
    let (_, mut view) = state();
    view.set_overscroll([0.1, 0.05]);
    // The window stays in the recording; its traces are drawn a tenth of the width to the
    // right, and its rows a twentieth of the height (one row of 20) down.
    assert_time(&view, 0.0..20.0);
    assert_eq!(view.top(), 0.0);
    let shown = view.shown();
    assert!(
        close(shown.start, -2.0) && close(shown.end, 18.0),
        "{shown:?}"
    );
    assert!(close(view.shown_top(), -1.0));
    assert!(close(view.x_at(0.0, 1000.0), 100.0));
    assert!(close(view.time_at(100.0, 1000.0), 0.0));
    // The first channel's row starts a row down; above it there is none.
    assert!(close(view.y_of_row(0.0, 400.0), 20.0));
    assert_eq!(view.channel_at(10.0, 400.0), None);
    assert_eq!(view.channel_at(30.0, 400.0), Some(view.row_channels()[0]));

    view.set_overscroll([0.0, f64::NAN]);
    assert_eq!(view.shown(), view.time());
    assert_eq!(view.shown_top(), view.top());
}

/// Seconds changes take in the tests that animate them.
const SECONDS: f64 = 0.15;

/// A view of [`state`] whose changes take [`SECONDS`], at time 0.
fn animated() -> (Recording, ViewState) {
    let (rec, mut view) = state();
    assert!(!view.advance(0.0, SECONDS));
    (rec, view)
}

/// Whether `x` lies strictly between `a` and `b`.
fn between(x: f64, a: f64, b: f64) -> bool {
    a.min(b) < x && x < a.max(b)
}

#[test]
fn view_actions_take_their_time_when_animated() {
    let (rec, mut view) = animated();
    let before = amplitudes(&rec, &view);
    view.apply(Action::ZoomOut);
    view.apply(Action::ScaleUp);
    // Drawn where they were until the next frame, which sets them off.
    assert_time(&view, 0.0..20.0);
    assert!(view.advance(0.0, SECONDS));
    assert_time(&view, 0.0..20.0);
    assert!(!view.arrived());
    // Halfway in time, more than halfway there (eased), the start staying.
    assert!(view.advance(SECONDS / 2.0, SECONDS));
    assert_eq!(view.start(), 0.0);
    assert!(
        between(view.span(), 20.0 * 2f64.sqrt(), 40.0),
        "{}",
        view.span()
    );
    // Where it is heading, all the way.
    assert_eq!(view.target_span(), 40.0);
    for (now, was) in amplitudes(&rec, &view).into_iter().zip(&before) {
        assert!(between(now, *was, was / SCALE_STEP), "{now} {was}");
    }
    assert!(view.tile_view(1000).time == view.time());
    // There at the end, and staying.
    assert!(!view.advance(SECONDS, SECONDS));
    assert!(view.arrived());
    assert_time(&view, 0.0..40.0);
    for (now, was) in amplitudes(&rec, &view).into_iter().zip(&before) {
        assert!(close(now, was / SCALE_STEP));
    }
}

#[test]
fn without_animation_changes_are_immediate() {
    let (_, mut view) = state();
    view.advance(0.0, 0.0);
    view.apply(Action::ZoomOut);
    assert_time(&view, 0.0..40.0);
    assert!(!view.advance(0.0, 0.0));
    // Turning animations off ends a change on its way.
    view.advance(0.0, SECONDS);
    view.apply(Action::Fit);
    view.advance(0.0, SECONDS);
    assert!(!view.advance(0.01, 0.0));
    assert_time(&view, 0.0..600.0);
}

#[test]
fn presses_add_up_from_where_the_window_is_drawn() {
    let (_, mut view) = animated();
    view.apply(Action::ZoomOut);
    view.advance(0.0, SECONDS);
    view.advance(0.05, SECONDS);
    let drawn = view.span();
    assert!(between(drawn, 20.0, 40.0));
    view.apply(Action::ZoomOut);
    // It sets off again from where it is drawn, toward both steps.
    view.advance(0.06, SECONDS);
    assert_eq!(view.span(), drawn);
    view.advance(0.06 + SECONDS / 2.0, SECONDS);
    assert!(between(view.span(), drawn, 80.0));
    view.advance(0.06 + SECONDS, SECONDS);
    assert_time(&view, 0.0..80.0);
}

#[test]
fn held_arrow_keys_scroll_on_from_where_the_window_is_drawn() {
    let (_, mut view) = animated();
    let mut last = 0.0;
    for frame in 1..=20 {
        // A key repeat every other frame of 1/60 s.
        if frame % 2 == 1 {
            view.apply(Action::PanRight);
        }
        view.advance(f64::from(frame) / 60.0, SECONDS);
        assert!(view.start() >= last, "frame {frame}");
        last = view.start();
    }
    // Ten quarter windows.
    view.advance(1.0, SECONDS);
    assert_time(&view, 50.0..70.0);
}

#[test]
fn a_gesture_carries_on_from_where_the_window_is_drawn() {
    let (_, mut view) = animated();
    view.apply(Action::PageRight);
    view.advance(0.0, SECONDS);
    view.advance(0.05, SECONDS);
    let drawn = view.start();
    assert!(between(drawn, 0.0, 20.0));
    // Dragging the traces left by a tenth of the area: the window stops where it is
    // drawn, then moves by two seconds, and stays there.
    view.gesture(
        Gesture::Pan { points: -100.0 },
        Area {
            width: 1000.0,
            height: 400.0,
        },
        None,
    );
    assert!(close(view.start(), drawn + 2.0));
    assert!(view.arrived());
    view.advance(1.0, SECONDS);
    assert!(close(view.start(), drawn + 2.0));
}

#[test]
fn a_scale_gesture_scales_what_is_drawn_and_where_it_goes() {
    let (rec, mut view) = animated();
    let before = amplitudes(&rec, &view);
    view.apply(Action::ScaleUp);
    view.advance(0.0, SECONDS);
    view.advance(0.05, SECONDS);
    let drawn = amplitudes(&rec, &view);
    view.gesture(
        Gesture::Scale { factor: 2.0 },
        Area {
            width: 1000.0,
            height: 400.0,
        },
        None,
    );
    for (now, was) in amplitudes(&rec, &view).into_iter().zip(&drawn) {
        assert!(close(now, was / 2.0), "{now} {was}");
    }
    // Then carries on to where both took it.
    view.advance(1.0, SECONDS);
    for (now, was) in amplitudes(&rec, &view).into_iter().zip(&before) {
        assert!(close(now, was / SCALE_STEP / 2.0));
    }
}

#[test]
fn long_moves_set_off_a_window_away() {
    let (_, mut view) = animated();
    view.apply(Action::ToEnd);
    view.advance(0.0, SECONDS);
    assert_time(&view, 560.0..580.0);
    view.advance(SECONDS, SECONDS);
    assert_time(&view, 580.0..600.0);

    view.go_to(100.0);
    view.advance(1.0, SECONDS);
    assert_time(&view, 120.0..140.0);
    view.advance(1.0 + SECONDS / 2.0, SECONDS);
    assert!(between(view.start(), 100.0, 120.0));
    view.advance(1.0 + SECONDS, SECONDS);
    assert_time(&view, 100.0..120.0);
}

#[test]
fn channels_scaled_alone_take_their_time_alone() {
    let (rec, mut view) = animated();
    let before = amplitudes(&rec, &view);
    view.select(ChannelId(3));
    view.apply(Action::ScaleSelectedUp);
    view.advance(0.0, SECONDS);
    view.advance(0.05, SECONDS);
    let midway = amplitudes(&rec, &view);
    for (c, (now, was)) in midway.iter().zip(&before).enumerate() {
        if c == 3 {
            assert!(between(*now, *was, was / SCALE_STEP));
        } else {
            assert_eq!(now, was);
        }
    }
    // Fitted amplitudes too.
    let eeg = ScaleGroup::Shared(ChannelKind::EEG, UnitKey::Quantity(Quantity::Voltage));
    view.set_amplitudes([(eeg, 1e-3)].into_iter().collect(), true);
    assert_eq!(amplitudes(&rec, &view), midway);
    view.advance(1.0, SECONDS);
    view.advance(1.0 + SECONDS / 2.0, SECONDS);
    assert!(between(
        view.channel_amplitude(ChannelId(0)),
        before[0],
        1e3
    ));
    view.advance(1.0 + SECONDS, SECONDS);
    assert!(close(view.channel_amplitude(ChannelId(0)), 1e3));
    assert!(close(
        view.channel_amplitude(ChannelId(3)),
        before[3] / SCALE_STEP
    ));
}

#[test]
fn row_actions_are_jumps_the_rows_slide_in() {
    let (_, mut view) = state();
    // 32 rows, 20 on screen.
    for action in [
        Action::LastChannels,
        Action::ChannelUp,
        Action::ChannelPageUp,
        Action::ChannelDown,
        Action::FirstChannels,
        Action::ChannelPageDown,
        Action::MoreChannels,
        Action::FewerChannels,
    ] {
        let jumps = view.jumps();
        act(&mut view, action);
        assert_eq!(view.jumps(), jumps + 1, "{action:?}");
    }
    // Not where the rows stay.
    act(&mut view, Action::FirstChannels);
    let jumps = view.jumps();
    act(&mut view, Action::FirstChannels);
    act(&mut view, Action::ChannelUp);
    assert_eq!(view.jumps(), jumps);
    // Nor scrolling, which follows the pointer.
    view.scroll_points(-30.0, 400.0);
    assert_eq!(view.jumps(), jumps);
}

/// Equal up to rounding, relative to their size however small.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

#[test]
fn sensitivities_snap_to_the_series() {
    let cases = [
        (8e-6, Snap::Nearest, 7e-6),
        (8.8e-6, Snap::Nearest, 1e-5),
        (8e-6, Snap::Up, 1e-5),
        (2e-6, Snap::Up, 2e-6),
        (2e-6, Snap::Nearest, 2e-6),
        (1e-6, Snap::Next, 1.5e-6),
        (1e-6, Snap::Previous, 7e-7),
        (7e-15, Snap::Next, 1e-14),
        (150.0, Snap::Previous, 100.0),
    ];
    for (value, snap, want) in cases {
        let got = snap_sensitivity(value, snap);
        assert!(same(got, want), "{value} {snap:?}: {got}");
    }
    for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let got = snap_sensitivity(value, Snap::Up);
        assert!(got == value || (got.is_nan() && value.is_nan()));
    }
}

/// Whether `value` is one of [`SENSITIVITIES`] times a power of ten.
fn in_series(value: f64) -> bool {
    let mantissa = value / 10f64.powf(value.log10().floor());
    SENSITIVITIES
        .iter()
        .any(|&m| same(m, mantissa) || same(m * 10.0, mantissa))
}

proptest! {
    /// Every snap lands in the series, on the side it says.
    #[test]
    fn snaps_land_in_the_series(exponent in -16.0..4.0f64) {
        let value = 10f64.powf(exponent);
        let up = snap_sensitivity(value, Snap::Up);
        let next = snap_sensitivity(value, Snap::Next);
        let previous = snap_sensitivity(value, Snap::Previous);
        let nearest = snap_sensitivity(value, Snap::Nearest);
        for x in [up, next, previous, nearest] {
            prop_assert!(in_series(x), "{x}");
        }
        prop_assert!(up >= value * (1.0 - 1e-9) && up <= next);
        prop_assert!(next > value && previous < value);
        prop_assert!(next / previous <= 1.5 * 1.5 + 1e-9);
        prop_assert!(nearest == up || nearest == previous);
    }
}

/// [`state`] in a trace area 200 mm tall: rows of 10 mm.
fn paper_state() -> (Recording, ViewState) {
    let (rec, mut view) = state();
    view.set_area_mm([300.0, 200.0]);
    assert!(view.set_paper_scale(true, false));
    (rec, view)
}

#[test]
fn paper_scale_needs_the_areas_size() {
    let (_, mut view) = state();
    assert!(!view.set_paper_scale(true, false));
    assert!(!view.paper_scale());
    assert_eq!(view.group_sensitivity(&eeg_group()), None);
    assert!(view.set_paper_scale(false, false));
    view.set_area_mm([300.0, f64::NAN]);
    assert!(!view.set_paper_scale(true, false));
}

fn eeg_group() -> ScaleGroup {
    ScaleGroup::Shared(ChannelKind::EEG, UnitKey::Quantity(Quantity::Voltage))
}

fn eog_group() -> ScaleGroup {
    ScaleGroup::Shared(ChannelKind::EOG, UnitKey::Quantity(Quantity::Voltage))
}

#[test]
fn paper_scale_keeps_amplitudes_per_millimeter() {
    let (_, mut view) = paper_state();
    // 7 µV/mm on rows of 10 mm: 70 µV per row.
    assert!(view.paper_scale());
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 7e-6));
    assert!(same(view.channel_amplitude(ChannelId(0)), 70.0));
    // Half as many rows, twice as tall: twice the amplitude per row.
    view.set_rows(10);
    assert!(same(view.channel_amplitude(ChannelId(0)), 140.0));
    // A smaller window: shorter rows.
    view.set_area_mm([300.0, 50.0]);
    assert!(same(view.channel_amplitude(ChannelId(0)), 35.0));
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 7e-6));
    // Back to amplitudes per row, as they were: 20 µV whatever the rows' height.
    assert!(view.set_paper_scale(false, false));
    assert_eq!(view.group_sensitivity(&eeg_group()), None);
    assert!(same(view.channel_amplitude(ChannelId(0)), 20.0));
    view.set_area_mm([300.0, 400.0]);
    assert!(same(view.channel_amplitude(ChannelId(0)), 20.0));
}

#[test]
fn turning_paper_scale_on_goes_to_the_standards() {
    let (_, mut view) = state();
    // Rows of 11.5 mm: EEG at 7 µV/mm, EOG at 15 µV/mm (0.15 mV over 10 mm).
    view.set_area_mm([300.0, 230.0]);
    assert!(view.set_paper_scale(true, false));
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 7e-6));
    assert!(same(view.group_sensitivity(&eog_group()).unwrap(), 15e-6));
    assert!(same(view.channel_amplitude(ChannelId(0)), 7.0 * 11.5));
    assert!(same(view.channel_amplitude(ChannelId(30)), 15e-3 * 11.5));
    // Stim codes keep their scale per row, whatever the rows' height.
    let stim = view.scale_group(ChannelId(31));
    assert_eq!(view.group_sensitivity(&stim), None);
    assert!(same(view.channel_amplitude(ChannelId(31)), 1.0));
    view.set_rows(10);
    assert!(same(view.channel_amplitude(ChannelId(31)), 1.0));
    act(&mut view, Action::ScaleUp);
    assert!(same(
        view.channel_amplitude(ChannelId(31)),
        1.0 / SCALE_STEP
    ));
}

#[test]
fn scaling_steps_through_the_series() {
    let (_, mut view) = paper_state();
    for want in [5e-6, 3e-6, 2e-6] {
        act(&mut view, Action::ScaleUp);
        assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), want));
    }
    assert!(same(view.channel_amplitude(ChannelId(0)), 20.0));
    for want in [3e-6, 5e-6, 7e-6, 1e-5] {
        act(&mut view, Action::ScaleDown);
        assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), want));
    }
    // Every group steps: EOG from 15 µV/mm.
    assert!(same(view.group_sensitivity(&eog_group()).unwrap(), 2e-5));
    // Pinching scales smoothly.
    view.gesture(
        Gesture::Scale { factor: 1.2 },
        Area {
            width: 800.0,
            height: 600.0,
        },
        None,
    );
    assert!(same(
        view.group_sensitivity(&eeg_group()).unwrap(),
        1e-5 / 1.2
    ));
    // The next step lands in the series again.
    act(&mut view, Action::ScaleUp);
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 7e-6));
}

#[test]
fn selected_channels_step_on_their_own() {
    let (rec, mut view) = paper_state();
    let before = amplitudes(&rec, &view);
    view.select(ChannelId(3));
    act(&mut view, Action::ScaleSelectedUp);
    assert!(same(view.channel_amplitude(ChannelId(3)), 50.0));
    assert!(view.scaled_alone(ChannelId(3)));
    let after = amplitudes(&rec, &view);
    for c in (0..before.len()).filter(|&c| c != 3) {
        assert_eq!(after[c], before[c], "channel {c}");
    }
    act(&mut view, Action::ScaleSelectedDown);
    act(&mut view, Action::ScaleSelectedDown);
    assert!(same(view.channel_amplitude(ChannelId(3)), 100.0));
}

#[test]
fn auto_scale_rounds_up_with_paper_scale() {
    let (_, mut view) = paper_state();
    // 25 µV per row of 10 mm fits at 2.5 µV/mm: 3 µV/mm keeps the traces within.
    view.set_amplitudes([(eeg_group(), 25e-6)].into_iter().collect(), true);
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 3e-6));
    assert!(same(view.channel_amplitude(ChannelId(0)), 30.0));
}

#[test]
fn default_scale_returns_to_the_standards() {
    let (_, mut view) = paper_state();
    act(&mut view, Action::ScaleUp);
    view.set_rows(10);
    // Rows of 20 mm at 7 µV/mm.
    act(&mut view, Action::DefaultScale);
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 7e-6));
    assert!(same(view.channel_amplitude(ChannelId(0)), 140.0));
    assert!(view.paper_scale());
}

#[test]
fn speeds_snap_to_paper_speeds() {
    let cases = [
        (40.0, Snap::Nearest, 30.0),
        (50.0, Snap::Nearest, 60.0),
        (30.0, Snap::Next, 60.0),
        (60.0, Snap::Next, 100.0),
        (10.0, Snap::Previous, 6.0),
        (7.0, Snap::Up, 10.0),
        (0.02, Snap::Previous, 0.015),
    ];
    for (value, snap, want) in cases {
        let got = snap_speed(value, snap);
        assert!(same(got, want), "{value} {snap:?}: {got}");
    }
}

fn speed(view: &ViewState) -> f64 {
    view.speed().expect("Paper Scale")
}

#[test]
fn paper_scale_keeps_the_paper_speed() {
    let (_, mut view) = state();
    assert_eq!(view.speed(), None);
    // 30 mm/s on 250 mm, from the same start.
    view.set_area_mm([250.0, 200.0]);
    assert_eq!(view.speed(), None);
    act(&mut view, Action::PanRight);
    assert!(view.set_paper_scale(true, false));
    assert!(same(speed(&view), 30.0));
    assert_time(&view, 5.0..5.0 + 250.0 / 30.0);
    // Twice as wide: twice the seconds, from the same start.
    view.set_area_mm([500.0, 200.0]);
    assert!(same(speed(&view), 30.0));
    assert_time(&view, 5.0..5.0 + 500.0 / 30.0);
    // The height doesn't change the time.
    view.set_area_mm([500.0, 100.0]);
    assert_time(&view, 5.0..5.0 + 500.0 / 30.0);
    // Back to the span from before, from the same start: resizing keeps it.
    assert!(view.set_paper_scale(false, false));
    assert_eq!(view.speed(), None);
    assert_time(&view, 5.0..25.0);
    view.set_area_mm([250.0, 100.0]);
    assert_time(&view, 5.0..25.0);
}

#[test]
fn zooming_steps_through_paper_speeds() {
    let (_, mut view) = paper_state();
    // 10 s on 300 mm.
    assert!(same(speed(&view), 30.0));
    for want in [60.0, 100.0, 150.0] {
        act(&mut view, Action::ZoomIn);
        assert!(same(speed(&view), want));
    }
    for want in [100.0, 60.0, 30.0, 20.0, 15.0] {
        act(&mut view, Action::ZoomOut);
        assert!(same(speed(&view), want));
    }
    assert_time(&view, 0.0..20.0);
    // Zooming smoothly leaves the series; Default Window returns to the paper speed.
    view.zoom(1.1, 0.0);
    assert!(same(speed(&view), 16.5));
    act(&mut view, Action::DefaultWindow);
    assert!(same(speed(&view), 30.0));
    // Never beyond the recording: 600 s at most.
    for _ in 0..20 {
        act(&mut view, Action::ZoomOut);
    }
    assert_time(&view, 0.0..600.0);
}

/// [`types::TypeSettings`] with `kind`'s Paper Scale sensitivity set to `value`.
fn with_sensitivity(kind: &ChannelKind, value: f64) -> types::TypeSettings {
    let mut types = types::TypeSettings::default();
    types.set_sensitivity(kind, Some(value));
    types
}

#[test]
fn a_types_sensitivity_is_where_it_starts_and_returns() {
    let (_, mut view) = state();
    view.set_type_settings(with_sensitivity(&ChannelKind::EEG, 1e-5));
    view.set_area_mm([300.0, 200.0]);
    // Turned on: EEG at its own, EOG at its standard (0.15 mV over 10 mm).
    assert!(view.set_paper_scale(true, false));
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 1e-5));
    assert!(same(view.group_sensitivity(&eog_group()).unwrap(), 15e-6));
    // Scaled, then back to it.
    act(&mut view, Action::ScaleUp);
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 7e-6));
    act(&mut view, Action::DefaultScale);
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 1e-5));
    // Set anew: there at once; removed: EEG's standard 7 µV/mm.
    view.set_type_settings(with_sensitivity(&ChannelKind::EEG, 2e-5));
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 2e-5));
    view.set_type_settings(types::TypeSettings::default());
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 7e-6));
    // Without Paper Scale, none.
    assert!(view.set_paper_scale(false, false));
    assert_eq!(view.group_sensitivity(&eeg_group()), None);
}

/// Turning Paper Scale on goes to the standards, whatever was drawn; turning it off returns
/// to what was drawn before, dropping what changed meanwhile.
#[test]
fn paper_scale_starts_at_the_standards() {
    let (_, mut view) = state();
    view.set_area_mm([300.0, 200.0]);
    act(&mut view, Action::ScaleUp);
    act(&mut view, Action::ScaleUp);
    act(&mut view, Action::ZoomIn);
    let drawn = view.group_amplitude(&eeg_group());
    let span = view.span();
    assert!(view.set_paper_scale(true, false));
    assert!(same(view.group_sensitivity(&eeg_group()).unwrap(), 7e-6));
    // 300 mm at 30 mm/s.
    assert!(same(view.span(), 10.0));
    assert!(same(view.speed().unwrap(), 30.0));
    act(&mut view, Action::ZoomOut);
    act(&mut view, Action::ScaleDown);
    assert!(view.set_paper_scale(false, false));
    assert!(same(view.group_amplitude(&eeg_group()), drawn));
    assert!(same(view.span(), span));
    // A paper speed of its own, for turning on and Default Window.
    view.set_paper_speed(15.0);
    assert!(view.set_paper_scale(true, false));
    assert!(same(view.span(), 20.0));
    act(&mut view, Action::ZoomIn);
    act(&mut view, Action::DefaultWindow);
    assert!(same(view.speed().unwrap(), 15.0));
}

/// Turning Paper Scale on or off animates as a view action does, unless asked not to.
#[test]
fn paper_scale_turns_on_and_off_animated() {
    let (_, mut view) = animated();
    view.set_area_mm([300.0, 200.0]);
    // 20 s and 20 µV per row to 10 s and 70 µV per row.
    assert!(view.set_paper_scale(true, true));
    assert!(view.advance(0.0, SECONDS));
    assert!(view.advance(SECONDS / 2.0, SECONDS));
    assert!(between(view.span(), 10.0, 20.0), "{}", view.span());
    let amplitude = view.channel_amplitude(ChannelId(0));
    assert!(between(amplitude, 20.0, 70.0), "{amplitude}");
    assert!(!view.advance(SECONDS, SECONDS));
    assert_time(&view, 0.0..10.0);
    assert!(close(view.channel_amplitude(ChannelId(0)), 70.0));
    // Off animates back to 20 s and 20 µV per row.
    assert!(view.set_paper_scale(false, true));
    assert!(view.advance(SECONDS, SECONDS));
    assert!(!view.arrived());
    assert!(!view.advance(2.0 * SECONDS, SECONDS));
    assert_time(&view, 0.0..20.0);
    assert!(close(view.channel_amplitude(ChannelId(0)), 20.0));
    // At once.
    assert!(view.set_paper_scale(true, false));
    assert!(view.arrived());
}

/// Turned on, Paper Scale keeps the traces of a group without a standard as tall, to the
/// next value of the series (no taller), in one motion: misc channels in µV don't pass by
/// their standard of 0.1 µV/mm on the way.
#[test]
fn paper_scale_keeps_the_height_of_groups_without_a_standard() {
    let microvolts = Unit {
        label: "uV".into(),
        to_si: Some(1e-6),
    };
    let rec = recording_in(&[
        (ChannelKind::EEG, microvolts.clone()),
        (ChannelKind::MISC, microvolts),
    ]);
    let mut view = ViewState::new(&rec);
    assert!(!view.advance(0.0, SECONDS));
    let misc = view.scale_group(ChannelId(1));
    view.set_amplitudes(
        std::collections::HashMap::from([(misc.clone(), 360e-6)]),
        false,
    );
    // Rows of 20 mm: 360 µV is 18 µV/mm, 20 µV/mm the next value of the series.
    view.set_area_mm([300.0, 40.0]);
    assert!(view.set_paper_scale(true, true));
    let mut amplitudes = vec![view.channel_amplitude(ChannelId(1))];
    let mut now = 0.0;
    while view.advance(now, SECONDS) {
        amplitudes.push(view.channel_amplitude(ChannelId(1)));
        now += SECONDS / 8.0;
    }
    amplitudes.push(view.channel_amplitude(ChannelId(1)));
    assert!(same(amplitudes[0], 360.0));
    assert!(same(*amplitudes.last().unwrap(), 400.0));
    assert!(
        amplitudes.windows(2).all(|w| w[1] >= w[0] - 1e-9),
        "{amplitudes:?}"
    );
    assert!(same(view.group_sensitivity(&misc).unwrap(), 20e-6));
}

/// Groups without a standard sensitivity are those in another quantity than their type's,
/// and those of a type without a quantity that no sensitivity was set for; none without
/// Paper Scale, and never stim channels.
#[test]
fn groups_without_a_standard() {
    let unit = |label: &str, to_si| Unit {
        label: label.into(),
        to_si,
    };
    let rec = recording_in(&[
        (ChannelKind::EEG, unit("uV", Some(1e-6))),
        (ChannelKind::EEG, unit("degC", None)),
        (ChannelKind::MISC, unit("uV", Some(1e-6))),
        (ChannelKind::STIM, unit("", None)),
    ]);
    let mut view = ViewState::new(&rec);
    let without = |view: &ViewState| -> Vec<bool> {
        (0..4)
            .map(|c| view.without_standard(&view.scale_group(ChannelId(c))))
            .collect()
    };
    view.set_area_mm([300.0, 40.0]);
    assert_eq!(without(&view), [false; 4]);
    assert!(view.set_paper_scale(true, false));
    assert_eq!(without(&view), [false, true, true, false]);
    view.set_type_settings(with_sensitivity(&ChannelKind::MISC, 2.0));
    assert_eq!(without(&view), [false, true, false, false]);
}

/// A type's sensitivity is in its quantity (V/mm for EEG); for a type without one, such as
/// misc, in its channels' own unit; channels in another quantity than their type's take
/// 0.1 of their own unit per millimeter.
#[test]
fn sensitivities_are_in_the_types_quantity_or_the_channels_unit() {
    let unit = |label: &str, to_si| Unit {
        label: label.into(),
        to_si,
    };
    let rec = recording_in(&[
        (ChannelKind::EEG, unit("uV", Some(1e-6))),
        (ChannelKind::EEG, unit("degC", None)),
        (ChannelKind::MISC, unit("uV", Some(1e-6))),
        (ChannelKind::MISC, unit("mV", Some(1e-3))),
    ]);
    let mut view = ViewState::new(&rec);
    view.set_type_settings(with_sensitivity(&ChannelKind::MISC, 2.0));
    view.set_area_mm([300.0, 40.0]);
    assert!(view.set_paper_scale(true, false));
    // Rows of 10 mm: 7 µV/mm, 0.1 °C/mm, and 2 µV/mm and 2 mV/mm (misc scales each
    // channel on its own), each in its channel's unit.
    let amplitudes: Vec<f64> = (0..4)
        .map(|c| view.channel_amplitude(ChannelId(c)))
        .collect();
    for (got, want) in amplitudes.into_iter().zip([70.0, 1.0, 20.0, 20.0]) {
        assert!(same(got, want), "{got} != {want}");
    }
    // Stim channels have none.
    let mut types = types::TypeSettings::default();
    types.set_sensitivity(&ChannelKind::STIM, Some(1.0));
    assert_eq!(types.sensitivity(&ChannelKind::STIM), None);
}

/// Every window that can't move any further is at the end, also where its start and length
/// don't add up to the duration, by rounding.
#[test]
fn the_end_is_found_despite_rounding() {
    let mut rounded = 0;
    for i in 0..400 {
        let rate = 100.0 + f64::from(i) * 1.37;
        let data = i16_rows(vec![vec![0.0; 20_011]]);
        let recording = Recording::new(single_grid(rate, data)).unwrap().0;
        let mut view = ViewState::new(&recording);
        view.zoom(1.3 + f64::from(i) * 0.01, 0.0);
        assert!(!view.at_end());
        view.apply(Action::ToEnd);
        assert!(view.at_end());
        // Drawn there at once.
        view.advance(0.0, 0.0);
        rounded += usize::from(view.time().end < view.duration());
    }
    assert!(rounded > 0, "nothing was rounded");
}
