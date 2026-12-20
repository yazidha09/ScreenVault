//! Large-library benchmark: `cargo run --release --bin bench -- 100000`
//!
//! Fills a temporary database with realistic text and measures what the interface actually calls.

use screenvault_core::db::Db;
use screenvault_core::search::{Query, Searcher, Sort};
use screenvault_core::{duplicates, library};
use std::time::Instant;

const COMMON: &[&str] = &[
    "file", "edit", "view", "window", "help", "settings", "search", "open", "save", "project", "user", "name",
    "error", "data", "page", "home", "new", "list", "message", "time",
];

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Pronounceable word; low indexes are far more frequent, as in real language.
fn word(rng: &mut Rng) -> String {
    let r = rng.below(1_000_000) as f64 / 1e6;
    let mut n = (r.powi(4) * 60_000.0) as u64;
    let mut s = String::new();
    for _ in 0..4 {
        s.push(b"bcdfghklmnprstvw"[(n % 16) as usize] as char);
        s.push(b"aeiou"[(n / 16 % 5) as usize] as char);
        n /= 80;
        if n == 0 {
            break;
        }
    }
    s
}

fn text(i: u64, rng: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..60 + rng.below(120) {
        if rng.below(4) == 0 {
            s += COMMON[rng.below(COMMON.len() as u64) as usize];
        } else {
            s += &word(rng);
        }
        s.push(' ');
    }
    if i % 1000 == 7 {
        s += "java.lang.NullPointerException at com.example.Main";
    }
    if i % 50 == 3 {
        s += "invoice total amount";
    }
    s
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn main() -> screenvault_core::Result<()> {
    let n: u64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(10_000);
    // With a folder as second argument the library is kept there, to try the app on it.
    let keep = std::env::args().nth(2);
    let dir = match &keep {
        Some(d) => d.into(),
        None => std::env::temp_dir().join(format!("screenvault-bench-{n}-{}", std::process::id())),
    };
    let path = dir.join("library.db");
    let db = Db::open(&path)?;
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);

    let t = Instant::now();
    let now = screenvault_core::now_ms();
    for start in (0..n).step_by(2_000) {
        db.write(|tx| {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO screenshots (file_path, filename, captured_at, imported_at, width, height, file_size,
                     file_format, ocr_text, sha256, perceptual_hash, difference_hash, managed, processing_status)
                 VALUES (?1, ?2, ?3, ?3, 1920, 1080, ?4, ?5, ?6, randomblob(32), ?7, ?8, 1, 'done')",
            )?;
            let mut link = tx.prepare_cached("INSERT INTO screenshot_collections VALUES (?1, ?2)")?;
            for i in start..(start + 2_000).min(n) {
                let at = now - rng.below(5 * 365 * 86_400_000) as i64;
                stmt.execute((
                    format!("X:/shots/{i}.png"),
                    format!("Screenshot {i}.png"),
                    at,
                    50_000 + rng.below(3_000_000) as i64,
                    if i % 5 == 0 { "jpg" } else { "png" },
                    text(i, &mut rng),
                    rng.next() as i64,
                    rng.next() as i64,
                ))?;
                if i % 4 == 0 {
                    link.execute((i as i64 + 1, 1 + (i / 4 % 6) as i64))?;
                }
            }
            Ok(())
        })?;
    }
    let secs = t.elapsed().as_secs_f64();
    println!("{n} records, indexed at {:.0}/s", n as f64 / secs);
    db.optimize()?;

    let t = Instant::now();
    drop(db);
    let db = Db::open(&path)?;
    let searcher = Searcher::default();
    let first = searcher.page(&db, &Query::default(), None, 120)?;
    println!("{:<34}{:>8.1} ms", "open database + first page", ms(t));
    assert!(n == 0 || !first.items.is_empty());

    let q = |text: &str| Query { text: text.into(), sort: Sort::Relevance, ..Default::default() };
    let cases: Vec<(&str, Vec<Query>)> = vec![
        ("rare term", vec![q("NullPointerException"), q("pointer exception"), q("java lang null")]),
        ("medium term (2%)", vec![q("invoice"), q("invoice total"), q("amount")]),
        ("very common term", vec![q("settings"), q("error message"), q("window")]),
        ("typing, 2-3 letters", vec![q("se"), q("er"), q("inv"), q("nul"), q("wi")]),
        ("no match", vec![q("zzqxy"), q("error zzqxy")]),
        ("typo or missing word", vec![q("nullpointerexeption"), q("the invoice of totel"), q("invoce qqxz amount")]),
        (
            "text + collection + type",
            vec![
                Query { collection_id: Some(1), formats: vec!["png".into()], ..q("error") },
                Query { collection_id: Some(2), formats: vec!["jpg".into()], ..q("invoice") },
            ],
        ),
        (
            "browse: name, size, old month",
            vec![
                Query { sort: Sort::Name, ..Default::default() },
                Query { sort: Sort::Size, ..Default::default() },
                Query { to: Some(now - 1000 * 86_400_000), ..Default::default() },
            ],
        ),
    ];
    let mut all = Vec::new();
    for (name, queries) in &cases {
        let mut times = Vec::new();
        for round in 0..15 {
            for base in queries {
                // A changing, irrelevant bound defeats the plan cache: every run is a cold plan.
                let query = Query { from: Some(round), ..base.clone() };
                let t = Instant::now();
                searcher.page(&db, &query, None, 120)?;
                times.push(ms(t));
            }
        }
        all.extend(times.iter().copied());
        times.sort_by(f64::total_cmp);
        println!("{name:<34}{:>8.1} ms median{:>8.1} ms p95", times[times.len() / 2], times[times.len() * 95 / 100]);
    }
    all.sort_by(f64::total_cmp);
    println!("{:<34}{:>8.1} ms median{:>8.1} ms p95", "ALL QUERIES", all[all.len() / 2], all[all.len() * 95 / 100]);

    let timed = |name: &str, f: &dyn Fn() -> screenvault_core::Result<()>| -> screenvault_core::Result<()> {
        let t = Instant::now();
        f()?;
        println!("{name:<34}{:>8.1} ms", ms(t));
        Ok(())
    };
    timed("count for a common term", &|| searcher.count(&db, &q("settings")).map(drop))?;
    timed("timeline", &|| library::timeline(&db).map(drop))?;
    timed("statistics", &|| library::stats(&db, &dir).map(drop))?;
    timed("exact duplicates", &|| duplicates::exact(&db).map(drop))?;
    timed("similar images", &|| duplicates::similar(&db, 5).map(drop))?;
    let size = std::fs::metadata(&path)?.len();
    println!("{:<34}{:>8.0} MB ({:.1} KB/record)", "database", size as f64 / 1e6, size as f64 / 1e3 / n as f64);
    println!("{:<34}{:>8.0} MB", "peak memory", peak_memory_mb());
    drop(db);
    if keep.is_none() {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

#[cfg(windows)]
fn peak_memory_mb() -> f64 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS::default();
    // SAFETY: `c` is a valid, correctly sized output buffer.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, std::mem::size_of_val(&c) as u32) };
    if ok.is_ok() { c.PeakWorkingSetSize as f64 / 1e6 } else { 0.0 }
}
#[cfg(not(windows))]
fn peak_memory_mb() -> f64 {
    0.0
}
