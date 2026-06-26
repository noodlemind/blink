use std::process::Command;
use std::time::Instant;

use serde::Serialize;

use crate::engine::{Blink, RecallOptions};
use crate::index::reindex::flush_queue_to_store;
use crate::index::store::Store;

const FIXTURE_CORPUS: &str = include_str!("../../../bench/fixture/corpus.txt");

#[derive(Serialize)]
pub struct BenchReport {
    pub capture_p50_ms: f64,
    pub capture_p95_ms: f64,
    pub recall_p50_ms: f64,
    pub recall_p95_ms: f64,
    pub startup_ms: f64,
}

pub fn run(engine: &Blink, json: bool) -> Result<BenchReport, Box<dyn std::error::Error>> {
    let paths = engine.paths();
    let _ = paths.ensure_dirs()?;

    for i in 0..5 {
        let _ = engine.capture(&format!("warmup {i}"))?;
    }
    let _ = flush_queue_to_store(paths)?;

    let mut capture_times = Vec::new();
    for i in 0..100 {
        let start = Instant::now();
        engine.capture(&format!("bench note {i}"))?;
        capture_times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let _ = flush_queue_to_store(paths)?;

    let store = Store::open(&paths.index_db())?;
    let _ = store.search_fts("bench", 5, None, None)?;

    let mut recall_times = Vec::new();
    for _ in 0..50 {
        let start = Instant::now();
        let _ = engine.recall(
            "bench",
            RecallOptions {
                limit: 10,
                ..Default::default()
            },
        )?;
        recall_times.push(start.elapsed().as_secs_f64() * 1000.0);
    }

    capture_times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    recall_times.sort_by(|a, b| a.partial_cmp(b).unwrap());

    let report = BenchReport {
        capture_p50_ms: percentile(&capture_times, 50),
        capture_p95_ms: percentile(&capture_times, 95),
        recall_p50_ms: percentile(&recall_times, 50),
        recall_p95_ms: percentile(&recall_times, 95),
        startup_ms: measure_startup_ms(),
    };

    if !json {
        println!("blink bench");
        println!("  capture P50: {:.2}ms", report.capture_p50_ms);
        println!("  capture P95: {:.2}ms", report.capture_p95_ms);
        println!("  recall P50: {:.2}ms", report.recall_p50_ms);
        println!("  recall P95: {:.2}ms", report.recall_p95_ms);
        println!("  cold start: {:.2}ms", report.startup_ms);
    }

    Ok(report)
}

fn percentile(sorted: &[f64], p: u32) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64) * (p as f64 / 100.0)).floor() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn measure_startup_ms() -> f64 {
    let exe = std::env::current_exe().ok();
    let Some(exe) = exe else {
        return 0.0;
    };
    let mut times = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let _ = Command::new(&exe).arg("help").output();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    percentile(&times, 50)
}

fn seed_quality_fixture(engine: &Blink) -> Result<(), Box<dyn std::error::Error>> {
    for line in FIXTURE_CORPUS.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        engine.capture(trimmed)?;
    }
    flush_queue_to_store(engine.paths())?;
    engine.reindex()?;
    Ok(())
}

pub fn run_quality(engine: &Blink, json: bool) -> Result<(), Box<dyn std::error::Error>> {
    seed_quality_fixture(engine)?;
    let fixture = include_str!("../../../bench/fixture/queries.json");
    let queries: Vec<serde_json::Value> = serde_json::from_str(fixture)?;
    let mut hits = 0u32;
    let total = queries.len() as u32;

    for item in queries {
        let query = item["query"].as_str().unwrap_or("");
        let expects: Vec<String> = item["expect_contains"]
            .as_array()
            .unwrap_or(&vec![])
            .iter()
            .filter_map(|v| v.as_str().map(str::to_lowercase))
            .collect();

        let results = engine.recall(
            query,
            RecallOptions {
                limit: 5,
                ..Default::default()
            },
        )?;
        let found = results.iter().any(|r| {
            let hay = r.display.to_lowercase();
            expects.iter().any(|e| hay.contains(e))
        });
        if found {
            hits += 1;
        }
    }

    if json {
        #[derive(Serialize)]
        struct Quality {
            matched: u32,
            total: u32,
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&Quality {
                matched: hits,
                total,
            })?
        );
    } else {
        println!("quality fixture: {hits}/{total} queries matched");
    }
    Ok(())
}
