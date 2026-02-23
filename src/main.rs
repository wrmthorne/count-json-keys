use std::env;
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};

use ahash::AHashMap;
use rayon::prelude::*;
use serde_json::Value;

type PathCounts = AHashMap<String, u64>;

fn collect_paths(value: &Value, path: &mut String, counts: &mut PathCounts) {
    match value {
        Value::Object(map) => {
            for (key, val) in map {
                let prev_len = path.len();
                path.push('.');
                path.push_str(key);
                // Strip the leading '.' before storing
                let stripped = &path[1..];
                if let Some(count) = counts.get_mut(stripped) {
                    *count += 1;
                } else {
                    counts.insert(stripped.to_string(), 1);
                }
                collect_paths(val, path, counts);
                path.truncate(prev_len);
            }
        }
        Value::Array(arr) => {
            for val in arr {
                let prev_len = path.len();
                path.push_str("[*]");
                // Strip leading '.' if the array is nested inside an object
                let stripped = path.strip_prefix('.').unwrap_or(path.as_str());
                if let Some(count) = counts.get_mut(stripped) {
                    *count += 1;
                } else {
                    counts.insert(stripped.to_string(), 1);
                }
                collect_paths(val, path, counts);
                path.truncate(prev_len);
            }
        }
        _ => {}
    }
}

fn merge_counts(mut a: PathCounts, b: PathCounts) -> PathCounts {
    // Always merge the smaller map into the larger to minimise rehashing
    if b.len() > a.len() {
        return merge_counts(b, a);
    }
    for (key, count) in b {
        *a.entry(key).or_insert(0) += count;
    }
    a
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!("Usage: {} <input.jsonl> <output.json>", args[0]);
        std::process::exit(1);
    }

    let input_path = &args[1];
    let output_path = &args[2];

    // Read all lines into memory; large read buffer to reduce syscall overhead
    let file = File::open(input_path)?;
    let reader = BufReader::with_capacity(1 << 20, file);
    let lines: Vec<String> = reader
        .lines()
        .filter_map(Result::ok)
        .filter(|l| !l.trim().is_empty())
        .collect();

    eprintln!("Processing {} lines...", lines.len());

    // Each rayon thread folds into its own PathCounts, then thread-local maps
    // are merged pairwise via reduce.
    let counts = lines
        .par_iter()
        .fold(PathCounts::default, |mut acc, line| {
            if let Ok(value) = serde_json::from_str::<Value>(line) {
                let mut path = String::with_capacity(64);
                collect_paths(&value, &mut path, &mut acc);
            }
            acc
        })
        .reduce(PathCounts::default, merge_counts);

    eprintln!("Found {} unique paths.", counts.len());

    // Sort by count descending, then alphabetically for stable output
    let mut pairs: Vec<(String, u64)> = counts.into_iter().collect();
    pairs.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    // Build an ordered serde_json::Map so the JSON preserves our sort order
    let json_map: serde_json::Map<String, serde_json::Value> = pairs
        .into_iter()
        .map(|(k, v)| (k, v.into()))
        .collect();

    let output_file = File::create(output_path)?;
    let mut writer = BufWriter::new(output_file);
    serde_json::to_writer(&mut writer, &json_map)?;
    writeln!(writer)?;
    writer.flush()?;

    Ok(())
}