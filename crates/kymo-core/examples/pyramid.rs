//! Builds the pyramid of every grid of a recording and reports the speed.
//!
//! ```text
//! cargo run --release -p kymo-core --example pyramid -- FILE [--threads N] [--sidecar DIR]
//!     [--filter HIGH_PASS LOW_PASS]
//! ```
//!
//! Without `--sidecar` the pyramid is kept in memory. With it, it is written to a sidecar
//! file in DIR, as the viewer does; an existing complete sidecar is reused, not rebuilt.
//! With `--filter` it is the pyramid of all channels filtered with these cutoffs in Hz (`-`
//! for none).
//! To time a build from disk rather than from the page cache, evict the file first (macOS:
//! `sudo purge`; Linux: `sync; echo 3 | sudo tee /proc/sys/vm/drop_caches`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use kymo_core::filter::{Band, Filtering};
use kymo_core::pyramid::{FilteredBuilder, PyramidBuilder, Sidecar};
use kymo_core::tile::SignalVersion;
use kymo_core::{GridId, Recording};

const USAGE: &str =
    "usage: pyramid FILE [--threads N] [--sidecar DIR] [--filter HIGH_PASS LOW_PASS]";
/// The version of the filtered signal, if there is one.
const FILTERED: SignalVersion = SignalVersion(1);

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (mut file, mut threads, mut sidecar, mut band) = (None, None, None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--threads" => {
                let n = args.next().context("--threads needs a value")?;
                threads = Some(n.parse::<usize>().context("invalid --threads")?);
            }
            "--sidecar" => {
                sidecar = Some(PathBuf::from(
                    args.next().context("--sidecar needs a directory")?,
                ))
            }
            "--filter" => {
                let mut cutoff = || -> Result<Option<f64>> {
                    let arg = args.next().context("--filter needs two values")?;
                    Ok(match arg.as_str() {
                        "-" => None,
                        hz => Some(hz.parse().context("invalid --filter")?),
                    })
                };
                let (high_pass, low_pass) = (cutoff()?, cutoff()?);
                band = Some(Band::new(high_pass, low_pass).context("invalid --filter")?);
            }
            _ if file.is_none() && !arg.starts_with('-') => file = Some(PathBuf::from(arg)),
            _ => bail!(USAGE),
        }
    }
    let file = file.context(USAGE)?;

    let start = Instant::now();
    let (rec, _) = Recording::new(kymo_core::open(&file)?)?;
    println!("opened in {:.3} s", start.elapsed().as_secs_f64());
    // Every file the samples come from (a BrainVision header and its data file, say).
    let mut bytes = 0.0;
    for source in rec.sources() {
        bytes += std::fs::metadata(source)?.len() as f64;
    }

    let filtering = band.map(|band| Arc::new(Filtering::new(&rec, |_| Some(band))));
    let start = Instant::now();
    let built = match &sidecar {
        Some(dir) => in_sidecar(&rec, dir, filtering, threads)?,
        None => {
            for g in (0..rec.grids().len() as u32).map(GridId) {
                match &filtering {
                    Some(filtering) => {
                        let filtering = Arc::clone(filtering);
                        finish_filtered(
                            FilteredBuilder::new(&rec, g, filtering, FILTERED)?,
                            threads,
                        )?;
                    }
                    None => finish(PyramidBuilder::new(&rec, g)?, threads)?,
                }
            }
            true
        }
    };
    let seconds = start.elapsed().as_secs_f64();
    if built {
        println!(
            "built {:.0} MB in {seconds:.2} s: {:.0} MB/s",
            bytes / 1e6,
            bytes / 1e6 / seconds
        );
    } else {
        println!("reused the complete sidecar, opened in {seconds:.3} s");
    }
    Ok(())
}

/// Builds the sidecar in `dir`; returns false if it was complete already.
fn in_sidecar(
    rec: &Recording,
    dir: &Path,
    filtering: Option<Arc<Filtering>>,
    threads: Option<usize>,
) -> Result<bool> {
    let filtered = filtering.is_some();
    let sidecar = match filtering {
        Some(filtering) => Sidecar::filtered(dir, rec, filtering, FILTERED)?,
        None => Sidecar::open_or_create(dir, rec)?,
    };
    if sidecar.is_complete() {
        return Ok(false);
    }
    for g in (0..rec.grids().len() as u32).map(GridId) {
        if filtered {
            // A grid too short for the first level, or without filtered channels, has none.
            if let Some(builder) = sidecar.filtered_builder(rec, g) {
                finish_filtered(builder, threads)?;
            }
        } else {
            let builder = sidecar
                .builder(rec, g)
                .context("another build holds this sidecar")?;
            finish(builder, threads)?;
        }
    }
    sidecar.finish()?;
    println!("sidecar: {}", sidecar.path().display());
    Ok(true)
}

fn finish(mut builder: PyramidBuilder<'_>, threads: Option<usize>) -> Result<()> {
    if let Some(n) = threads {
        builder = builder.with_threads(n);
    }
    builder.finish()?;
    Ok(())
}

fn finish_filtered(mut builder: FilteredBuilder<'_>, threads: Option<usize>) -> Result<()> {
    if let Some(n) = threads {
        builder = builder.with_threads(n);
    }
    builder.finish()?;
    Ok(())
}
