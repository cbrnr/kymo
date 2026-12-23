//! The time from asking for a filtered view of 20 s until all its tiles are there, as the
//! viewer asks for them: on a screen of 32 channels and with all channels. The files are in
//! the page cache.

// Benchmark code: panicking on a broken input is the point.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use kymo_core::ChannelId;
use kymo_core::filter::{Band, Filtering};
use kymo_core::service::{PyramidStore, ServiceOptions, TileService};
use kymo_core::tile::{View, tiles_for_view};

fn filtered_view(c: &mut Criterion) {
    for (preset, seconds) in [
        ("edf-64ch-1h", 600),
        ("edf-306ch-1h", 300),
        ("bdf-256ch-8h", 300),
    ] {
        let rec = Arc::new(common::open(&common::generated(preset, seconds)));
        let (send, tile_done) = mpsc::channel();
        let options = ServiceOptions::new(PyramidStore::Memory);
        let service = TileService::new(Arc::clone(&rec), options, move || {
            let _ = send.send(());
        })
        .unwrap();
        while !service.progress().complete {
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut group = c.benchmark_group(format!("filtered 20 s of {preset}"));
        group
            .sample_size(20)
            .measurement_time(Duration::from_secs(2));
        let mut generation = 0;
        for channels in [32, rec.channels().len() as u32] {
            for (high_pass, low_pass) in [
                (Some(0.5), Some(40.0)),
                (Some(0.1), Some(40.0)),
                (None, Some(40.0)),
            ] {
                let band = Band::new(high_pass, low_pass).unwrap();
                let version = service.filtered(Filtering::new(&rec, |_| Some(band)));
                let view = View {
                    version,
                    time: 140.0..160.0,
                    width_px: 1920,
                    channels: (0..channels).map(ChannelId).collect(),
                };
                let keys = tiles_for_view(&rec, &view);
                let name = format!("{channels} channels, {high_pass:?} to {low_pass:?} Hz");
                group.bench_function(name, |b| {
                    b.iter_custom(|n| {
                        let mut total = Duration::ZERO;
                        for _ in 0..n {
                            // The last tile is cached just before its worker lets go of its
                            // key, which would not be computed again until then.
                            std::thread::sleep(Duration::from_millis(2));
                            service.cache().clear();
                            while tile_done.try_recv().is_ok() {}
                            generation += 1;
                            let start = Instant::now();
                            service.submit(generation, keys.iter().copied());
                            while !keys.iter().all(|k| service.cache().contains(k)) {
                                assert!(start.elapsed().as_secs() < 20, "tiles never came");
                                let _ = tile_done.recv_timeout(Duration::from_millis(100));
                            }
                            total += start.elapsed();
                        }
                        total
                    })
                });
            }
        }
        group.finish();
    }
}

criterion_group!(benches, filtered_view);
criterion_main!(benches);
