use crate::chunk;
use crate::repo::hash;
use crate::search::microbench as search;
use crate::vectors::{self, Embedder, Model};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::hint::black_box;
use std::time::Instant;

const DIMENSIONS: usize = 384;
const WARMUP: usize = 3;
const RECORD_PREFIX: &str = "nunc-micro ";

type Case = (&'static str, fn(usize) -> Result<Measurement>);
const CASES: &[Case] = &[
    ("cosine-10k", |n| cosine(n, 10_000, 4)),
    ("cosine-100k", |n| cosine(n, 100_000, 1)),
    ("decode-cosine-10k", |n| decode_cosine(n, 10_000, 4)),
    ("decode-cosine-100k", |n| decode_cosine(n, 100_000, 1)),
    ("hash-4k", |n| hash_bytes(n, 4 * 1024, 4096)),
    ("hash-256k", |n| hash_bytes(n, 256 * 1024, 128)),
    ("layout-4k", |n| layout(n, 4 * 1024, 256)),
    ("layout-256k", |n| layout(n, 256 * 1024, 16)),
    ("top-k-10k-5", |n| search::top_k(n, 10_000, 5, false, 80)),
    ("top-k-100k-100", |n| {
        search::top_k(n, 100_000, 100, true, 8)
    }),
    ("fusion-100", |n| search::fusion(n, 100, 256)),
    ("fusion-1000", |n| search::fusion(n, 1000, 40)),
    ("json-5", |n| search::json(n, 5, 1000)),
    ("json-100", |n| search::json(n, 100, 50)),
];

#[derive(Serialize)]
pub(crate) struct Measurement {
    unit: &'static str,
    units: usize,
    iterations: usize,
    warmup: usize,
    elapsed_ns: Vec<u128>,
    cpu_ns: Vec<u128>,
}

pub(crate) fn measure<T>(
    samples: usize,
    iterations: usize,
    unit: &'static str,
    units: usize,
    mut operation: impl FnMut() -> Result<T>,
) -> Result<Measurement> {
    measure_with(samples, iterations, unit, units, || (), |_| operation())
}

pub(crate) fn measure_with<T, S>(
    samples: usize,
    iterations: usize,
    unit: &'static str,
    units: usize,
    mut prepare: impl FnMut() -> S,
    mut operation: impl FnMut(&mut S) -> Result<T>,
) -> Result<Measurement> {
    let mut elapsed_ns = Vec::with_capacity(samples);
    let mut cpu_ns = Vec::with_capacity(samples);
    for sample in 0..WARMUP + samples {
        let mut fixture = prepare();
        let cpu_started = thread_cpu_ns()?;
        let started = Instant::now();
        for _ in 0..iterations {
            black_box(operation(&mut fixture)?);
        }
        let elapsed = started.elapsed().as_nanos();
        let cpu = thread_cpu_ns()? - cpu_started;
        if sample >= WARMUP {
            elapsed_ns.push(elapsed);
            cpu_ns.push(cpu);
        }
    }
    Ok(Measurement {
        unit,
        units,
        iterations,
        warmup: WARMUP,
        elapsed_ns,
        cpu_ns,
    })
}

fn thread_cpu_ns() -> Result<u128> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // The pointer is valid for one writable timespec for the duration of this call.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) } != 0 {
        return Err(std::io::Error::last_os_error()).context("read benchmark thread clock");
    }
    let seconds = u128::try_from(time.tv_sec).context("negative CPU seconds")?;
    let nanos = u128::try_from(time.tv_nsec).context("negative CPU nanoseconds")?;
    Ok(seconds * 1_000_000_000 + nanos)
}

#[test]
#[ignore = "release performance harness"]
fn sample() -> Result<()> {
    let Some(case) = std::env::var_os("NUNC_MICRO_CASE") else {
        return Ok(());
    };
    ensure!(
        !cfg!(debug_assertions),
        "use a release build for benchmarks"
    );
    let case = case.to_str().context("benchmark case must be UTF-8")?;
    if case == "list" {
        let names: Vec<_> = CASES.iter().map(|(name, _)| *name).collect();
        println!("{RECORD_PREFIX}{}", serde_json::to_string(&names)?);
        return Ok(());
    }
    let samples = std::env::var("NUNC_MICRO_SAMPLES")
        .unwrap_or_else(|_| "15".into())
        .parse::<usize>()
        .context("invalid sample count")?;
    ensure!((1..=100).contains(&samples), "expected 1 to 100 samples");
    let (_, run) = CASES
        .iter()
        .find(|(name, _)| *name == case)
        .context("unknown benchmark case")?;
    println!("{RECORD_PREFIX}{}", serde_json::to_string(&run(samples)?)?);
    Ok(())
}

fn vector(row: usize) -> [f32; DIMENSIONS] {
    std::array::from_fn(|column| {
        let value = (row.wrapping_mul(47) + column * 31 + (row & 15) * (column & 7)) % 509;
        (value as f32 - 254.0) / 254.0
    })
}

fn cosine(samples: usize, count: usize, iterations: usize) -> Result<Measurement> {
    let query = vector(42);
    let norm = vectors::norm(&query, DIMENSIONS)?;
    let candidates: Vec<_> = (0..count).map(vector).collect();
    measure(samples, iterations, "vectors", count, || {
        let mut sum = 0.0;
        for candidate in black_box(&candidates) {
            sum += vectors::cosine(&query, norm, candidate)?;
        }
        Ok(sum)
    })
}

fn decode_cosine(samples: usize, count: usize, iterations: usize) -> Result<Measurement> {
    let query = vector(42);
    let norm = vectors::norm(&query, DIMENSIONS)?;
    let mut blobs = Vec::with_capacity(count * DIMENSIONS * 4);
    for row in 0..count {
        blobs.extend(vectors::encode(&vector(row), DIMENSIONS)?);
    }
    measure(samples, iterations, "vectors", count, || {
        let mut sum = 0.0;
        for blob in black_box(&blobs).as_chunks::<{ DIMENSIONS * 4 }>().0 {
            let candidate = vectors::decode(blob, DIMENSIONS)?;
            sum += vectors::cosine(&query, norm, &candidate)?;
        }
        Ok(sum)
    })
}

fn hash_bytes(samples: usize, bytes: usize, iterations: usize) -> Result<Measurement> {
    let body: Vec<_> = (0..bytes).map(|pos| (pos % 251) as u8).collect();
    measure(samples, iterations, "bytes", bytes, || {
        Ok(hash(black_box(&body)))
    })
}

struct OfflineLayout;

impl Embedder for OfflineLayout {
    fn model(&self) -> Model {
        Model {
            id: "benchmark-offline",
            revision: "v1",
            dimensions: DIMENSIONS,
        }
    }

    fn passages(&mut self, _: &[&str]) -> Result<Vec<Vec<f32>>> {
        bail!("structural benchmark does not perform inference")
    }

    fn token_offsets(&self, text: &str) -> Result<Vec<(usize, usize)>> {
        Ok(chunk::offline_token_offsets(text).collect())
    }
}

fn layout(samples: usize, bytes: usize, iterations: usize) -> Result<Measurement> {
    let section = "## Publication and consistency\n\n- Stage the writer's changes.\n- Keep readers on the old revision.\n\n`git status` checks the worktree. Résumé notes include 日本語.\n\n```rust\nlet revision = 42;\n```\n\n";
    let body = format!(
        "# Source sync\n\n{}",
        section.repeat(bytes.div_ceil(section.len()))
    );
    let settings = chunk::Settings::default();
    let mut model = OfflineLayout;
    measure(samples, iterations, "bytes", body.len(), || {
        chunk::layout(black_box(&body), true, &settings, &mut model)
    })
}
