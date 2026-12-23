//! Display filters: their gains and values against SciPy's, and parts of a run against the
//! whole.

use kymo_core::filter::{Band, BandError, Filter, MIN_CUTOFF};
use proptest::prelude::*;

fn filter(high_pass: Option<f64>, low_pass: Option<f64>, rate: f64) -> Filter {
    Filter::new(Band::new(high_pass, low_pass).unwrap(), rate).unwrap()
}

/// `x` filtered as a whole run.
fn whole(filter: &Filter, x: &[f64]) -> Vec<f64> {
    part(filter, x, 0..x.len())
}

/// `span` of the run `x`, filtered from its context alone.
fn part(filter: &Filter, x: &[f64], span: std::ops::Range<usize>) -> Vec<f64> {
    let n = x.len() as u64;
    let span = span.start as u64..span.end as u64;
    let context = filter.context(n, &span);
    let samples: Vec<[f64; 1]> = x[context.start as usize..context.end as usize]
        .iter()
        .map(|&v| [v])
        .collect();
    let out = filter.apply(n, span, &samples);
    out.into_iter().map(|[v]| v).collect()
}

/// High-pass, low-pass, sampling rate, and frequencies with their gains.
type Gains = (Option<f64>, Option<f64>, f64, &'static [(f64, f64)]);

/// From SciPy 1.18: `abs(sosfreqz(butter(4, …, output="sos"), f, fs=fs)[1]) ** 2`.
#[allow(clippy::excessive_precision)]
const GAINS: &[Gains] = &[
    (
        Some(0.01),
        None,
        1000.0,
        &[
            (0.0033333333333333335, 0.00015239264413455074),
            (0.01, 0.5000000138143105),
            (0.02, 0.9961089692230745),
        ],
    ),
    (
        Some(0.1),
        None,
        256.0,
        &[
            (0.03333333333333333, 0.0001523920193053818),
            (0.1, 0.5000000000342685),
            (0.2, 0.9961089960996591),
        ],
    ),
    (
        Some(1.0),
        None,
        20000.0,
        &[
            (0.3333333333333333, 0.00015239255320866776),
            (1.0, 0.5000000009777227),
            (2.0, 0.9961089500888055),
        ],
    ),
    (
        Some(100.0),
        None,
        256.0,
        &[
            (33.333333333333336, 3.3513403736166395e-07),
            (100.0, 0.4999999999999999),
        ],
    ),
    (
        None,
        Some(40.0),
        256.0,
        &[
            (13.333333333333334, 0.9999171484567067),
            (40.0, 0.5000000000000002),
            (80.0, 0.00026465481702116477),
        ],
    ),
    (
        None,
        Some(0.5),
        1000.0,
        &[
            (0.16666666666666666, 0.9998476083214067),
            (0.5, 0.4999999999998911),
            (1.0, 0.003890974076827461),
        ],
    ),
    (
        None,
        Some(120.0),
        256.0,
        &[(40.0, 0.9999999999410019), (120.0, 0.5000000000000029)],
    ),
    (
        Some(0.5),
        Some(40.0),
        256.0,
        &[
            (0.25, 0.003630928793286446),
            (0.5, 0.4999999999971007),
            (4.47213595499958, 0.9999999999999991),
            (40.0, 0.5000000000000003),
            (42.0, 0.3834134867422845),
        ],
    ),
    (
        Some(0.1),
        Some(40.0),
        2000.0,
        &[
            (0.05, 0.003833328358181512),
            (0.1, 0.5000000025192577),
            (2.0, 0.9999999999916298),
            (40.0, 0.4999999999999784),
            (42.0, 0.4029306554967904),
        ],
    ),
    (
        Some(10.0),
        Some(12.0),
        500.0,
        &[
            (5.0, 1.5223277838876846e-08),
            (10.0, 0.5000000000000124),
            (10.954451150103322, 0.9999999999999869),
            (12.0, 0.5000000000000688),
            (12.600000000000001, 0.030866883299095347),
        ],
    ),
    (
        Some(0.01),
        Some(900.0),
        2000.0,
        &[
            (0.005, 0.003890997147267943),
            (0.01, 0.5000001494846418),
            (3.0, 1.0000000000004525),
            (900.0, 0.4999999999999963),
            (945.0, 0.00793149717980243),
        ],
    ),
];

#[test]
fn gains_match_scipy() {
    for &(high_pass, low_pass, rate, gains) in GAINS {
        let filter = filter(high_pass, low_pass, rate);
        for &(f, want) in gains {
            let got = filter.gain(f);
            assert!(
                (got - want).abs() < 1e-6,
                "{high_pass:?}-{low_pass:?} at {rate}: gain {got} at {f} Hz, not {want}"
            );
        }
    }
}

/// Against `sosfiltfilt(sos, x, padtype="odd", padlen=599)` of SciPy 1.18.
#[test]
fn values_match_scipy() {
    let x: Vec<f64> = (0..600)
        .map(|i| {
            let t = f64::from(i);
            let step = if i >= 250 { 200.0 } else { 0.0 };
            1000.0 + 0.5 * t + 20.0 * (t * 0.9).sin() + 30.0 * (t * 0.05).cos() + step
        })
        .collect();
    let at = [0, 1, 100, 249, 250, 400, 599];
    let cases = [
        (
            (Some(1.0), None),
            [0.0, 16.74776, 19.65600, -111.11015, 83.51888, 19.86013, 0.0],
        ),
        (
            (None, Some(20.0)),
            [
                1030.0, 1045.54152, 1075.73218, 1197.39248, 1277.24004, 1430.71540, 1483.63596,
            ],
        ),
        (
            (Some(1.0), Some(20.0)),
            [0.0, 16.37665, 19.57660, -51.46441, 23.81879, 18.94681, 0.0],
        ),
    ];
    for ((high_pass, low_pass), want) in cases {
        let y = whole(&filter(high_pass, low_pass, 100.0), &x);
        for (i, want) in at.into_iter().zip(want) {
            let got = y[i];
            assert!(
                (got - want).abs() < 0.02,
                "{high_pass:?}-{low_pass:?}: {got} at {i}, not {want}"
            );
        }
    }
}

/// A high-pass removes an offset wholly, a low-pass keeps it, in runs of any length.
#[test]
fn constants() {
    for n in [1, 2, 3, 50, 5000] {
        let x = vec![-3e5; n];
        for y in whole(&filter(Some(0.1), None, 250.0), &x) {
            assert!(y.abs() < 1e-3, "{y} of {n}");
        }
        for y in whole(&filter(None, Some(40.0), 250.0), &x) {
            assert!((y + 3e5).abs() < 1e-3, "{y} of {n}");
        }
    }
}

/// Channels filtered together get the values they get alone.
#[test]
fn channels_are_independent() {
    let filter = filter(Some(1.0), Some(30.0), 200.0);
    let channel = |l: usize| -> Vec<f64> {
        (0..1500)
            .map(|i| ((i * (l + 3)) as f64 * 0.1).sin() * 10f64.powi(l as i32) + l as f64)
            .collect()
    };
    let channels: Vec<Vec<f64>> = (0..4).map(channel).collect();
    let together: Vec<[f64; 4]> = (0..1500)
        .map(|i| std::array::from_fn(|l| channels[l][i]))
        .collect();
    let out = filter.apply(1500, 0..1500, &together);
    for (l, x) in channels.iter().enumerate() {
        let got: Vec<f64> = out.iter().map(|v| v[l]).collect();
        assert_eq!(got, whole(&filter, x));
    }
}

#[test]
fn bands() {
    assert_eq!(
        Band::new(Some(40.0), Some(40.0)),
        Err(BandError::Empty {
            high_pass: 40.0,
            low_pass: 40.0
        })
    );
    for bad in [0.0, -1.0, MIN_CUTOFF / 2.0, f64::INFINITY] {
        assert_eq!(
            Band::new(Some(bad), None),
            Err(BandError::InvalidCutoff(bad))
        );
        assert_eq!(
            Band::new(None, Some(bad)),
            Err(BandError::InvalidCutoff(bad))
        );
    }
    assert!(Band::new(Some(f64::NAN), None).is_err());
    assert!(Band::new(Some(MIN_CUTOFF), None).is_ok());
}

/// Cutoffs from half the sampling rate up are left out.
#[test]
fn cutoffs_beyond_the_rate() {
    let band = |h, l| Band::new(h, l).unwrap();
    assert_eq!(Filter::new(band(None, None), 100.0), None);
    assert_eq!(Filter::new(band(None, Some(50.0)), 100.0), None);
    assert_eq!(Filter::new(band(Some(50.0), Some(70.0)), 100.0), None);
    assert_eq!(
        Filter::new(band(Some(1.0), Some(50.0)), 100.0),
        Filter::new(band(Some(1.0), None), 100.0)
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Any part of a run, filtered from its context, has the values of the whole run: within
    /// 0.02% of the signal's steps and drift, however large its offset is.
    #[test]
    fn parts_match_the_whole(
        rate in prop::sample::select(vec![100.0, 256.0, 1000.0]),
        high_pass in prop::option::of(0.3..20.0),
        width in prop::option::of(1.0f64..60.0),
        seed in any::<u64>(),
        len in 1usize..30_000,
        cut in (0.0..1.0, 0.0..1.0),
    ) {
        let low_pass = width.map(|w: f64| high_pass.unwrap_or(0.0) + w);
        let band = Band::new(high_pass, low_pass).unwrap();
        let Some(filter) = Filter::new(band, rate) else {
            return Ok(());
        };
        // An offset, a random walk, noise and steps, about 1 in size.
        let mut state = seed | 1;
        let mut random = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        let mut walk = 1e3;
        let x: Vec<f64> = (0..len)
            .map(|_| {
                walk += random() * 0.02;
                if random() > 0.4995 {
                    walk += random().signum();
                }
                walk + random() * 0.1
            })
            .collect();
        let all = whole(&filter, &x);
        let (a, b) = ((cut.0 * len as f64) as usize, (cut.1 * len as f64) as usize);
        let span = a.min(b)..a.max(b);
        let got = part(&filter, &x, span.clone());
        prop_assert_eq!(got.len(), span.len());
        let scale = x.iter().fold(1.0f64, |m, v| m.max((v - x[0]).abs()));
        for (k, (got, want)) in got.iter().zip(&all[span]).enumerate() {
            prop_assert!(
                (got - want).abs() < 2e-4 * scale,
                "{} not {} at {} of the part, scale {}", got, want, k, scale
            );
        }
    }
}
