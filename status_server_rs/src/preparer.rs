//! preparer — Scans ~/json/ for videos, downloads and extracts frames
//!
//! Runs independently of gpu_scheduler. No GPU needed.
//! For each JSON in ~/json/:
//!   1. Download video via yt-dlp → ~/jobs/<id>/<id>.mkv
//!   2. Extract frames via ffmpeg → ~/jobs/<id>/frames_in/
//!   3. Mark as ready (frames_in exists with frames)
//!
//! gpu_scheduler picks up videos that have frames_in/ ready.
//! Polls every 10 seconds for new JSON files.
//!
//! Usage: preparer [--poll-interval N]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;
use std::collections::{HashMap, HashSet};

/// A download or extraction shorter than this fraction of YouTube's duration is
/// treated as truncated (2026-03: 045a SIBERIA and 070c KMARA were enhanced from
/// cut-off downloads and uploaded at 584s/1775s and 448s/1757s).
const MIN_COMPLETE: f64 = 0.95;
const MAX_DOWNLOAD_ATTEMPTS: u32 = 3;

fn main() {
    let args: Vec<String> = env::args().collect();
    let poll_secs: u64 = args.iter().position(|a| a == "--poll-interval")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);

    let home = PathBuf::from(env::var("HOME").unwrap_or("/root".into()));
    let json_dir = home.join("json");
    let jobs_dir = home.join("jobs");
    let _ = fs::create_dir_all(&json_dir);
    let _ = fs::create_dir_all(&jobs_dir);

    eprintln!("=== Preparer started (poll={}s) ===", poll_secs);

    // Track what we've already prepared to avoid re-processing
    let mut prepared: HashSet<String> = HashSet::new();
    let mut attempts: HashMap<String, u32> = HashMap::new();

    loop {
        // Scan ~/json/ for video JSONs
        if let Ok(entries) = fs::read_dir(&json_dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let name = entry.file_name().to_string_lossy().to_string();
                // Process both .json and .json.processing files
                if !name.contains(".json") { continue; }

                let json_path = entry.path();
                let content = match fs::read_to_string(&json_path) {
                    Ok(c) => c,
                    Err(_) => continue,
                };
                let v: serde_json::Value = match serde_json::from_str(&content) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                let id = match v.get("video_id").and_then(|s| s.as_str()) {
                    Some(id) => id.to_string(),
                    None => continue,
                };

                // Skip if already prepared
                if prepared.contains(&id) { continue; }

                let work_dir = jobs_dir.join(&id);
                let fi_dir = work_dir.join("frames_in");

                // YouTube's duration from the JSON deploy.sh uploaded (0 = unknown → no check)
                let expected_secs = v.get("duration_seconds").and_then(|d| d.as_f64()).unwrap_or(0.0);
                let fps = v.get("fps").and_then(|d| d.as_f64()).unwrap_or(0.0);
                let expected_frames = (expected_secs * fps) as u64;

                // Frames left by an extraction that was interrupted (preparer restart) are
                // incomplete; once total_frames is written, upscale.py deletes inputs as it
                // goes, so the count is only meaningful before hand-off.
                if v.get("total_frames").is_none() && expected_frames > 0 {
                    let n = count_frames(&fi_dir);
                    if n > 0 && (n as f64) < expected_frames as f64 * MIN_COMPLETE {
                        eprintln!("[preparer] {} — only {} of ~{} frames in frames_in (interrupted extraction?) — re-extracting", id, n, expected_frames);
                        let _ = fs::remove_dir_all(&fi_dir);
                    }
                }

                // Skip if frames already extracted — but ensure total_frames is in JSON
                if fi_dir.exists() && count_frames(&fi_dir) > 0 {
                    let n = count_frames(&fi_dir);
                    eprintln!("[preparer] {} — frames already exist ({})", id, n);
                    // Write total_frames if missing (gpu_scheduler waits for this)
                    if let Ok(mut j) = serde_json::from_str::<serde_json::Value>(&content) {
                        if j.get("total_frames").is_none() {
                            j["total_frames"] = serde_json::json!(n);
                            let _ = fs::write(&json_path, serde_json::to_string_pretty(&j).unwrap_or_default());
                            eprintln!("[preparer] {} — wrote total_frames={} to JSON", id, n);
                        }
                    }
                    prepared.insert(id);
                    continue;
                }

                // Check disk space before downloading (need at least 50GB free)
                let free_gb = get_free_disk_gb("/");
                if free_gb < 50 {
                    eprintln!("[preparer] {} — skipping, only {}GB free (need 50GB+)", id, free_gb);
                    continue;
                }

                // Prepare this video
                eprintln!("[preparer] {} — starting download + extract ({}GB free)", id, free_gb);
                let _ = fs::create_dir_all(&fi_dir);
                let _ = fs::create_dir_all(work_dir.join("frames_out"));

                let input = work_dir.join(format!("{}.mkv", id));

                // Download if needed
                if !input.exists() {
                    eprintln!("[preparer] {} — downloading...", id);
                    let template = format!("{}/{}.%(ext)s", work_dir.display(), id);
                    let mut dl_args = vec![
                        "--remote-components".to_string(), "ejs:github".to_string(),
                        "-o".to_string(), template,
                        "--merge-output-format".to_string(), "mkv".to_string(),
                    ];
                    let cookies = home.join("cookies.txt");
                    if cookies.exists() {
                        dl_args.push("--cookies".to_string());
                        dl_args.push(cookies.to_string_lossy().to_string());
                    }
                    dl_args.push(format!("https://www.youtube.com/watch?v={}", id));
                    let dl_ok = Command::new("yt-dlp")
                        .args(&dl_args.iter().map(|s| s.as_str()).collect::<Vec<_>>())
                        .stdout(Stdio::inherit()).stderr(Stdio::inherit())
                        .status().map(|s| s.success()).unwrap_or(false);
                    if !dl_ok {
                        // A failed run leaves partial per-format files (<id>.f137.mp4, *.part)
                        // that the rename below would otherwise mistake for the video.
                        let n = attempts.entry(id.clone()).or_insert(0);
                        *n += 1;
                        eprintln!("[preparer] {} — yt-dlp FAILED (attempt {}/{}), discarding partial files", id, n, MAX_DOWNLOAD_ATTEMPTS);
                        remove_partial_downloads(&work_dir);
                        if *n >= MAX_DOWNLOAD_ATTEMPTS {
                            eprintln!("[preparer] {} — giving up after {} attempts", id, n);
                            prepared.insert(id);
                        }
                        continue;
                    }

                    // yt-dlp may produce different filename — find and rename
                    if !input.exists() {
                        if let Ok(entries) = fs::read_dir(&work_dir) {
                            for e in entries.filter_map(|e| e.ok()) {
                                let n = e.file_name().to_string_lossy().to_string();
                                if (n.ends_with(".mkv") || n.ends_with(".mp4"))
                                    && !n.contains("_2x") && !n.contains("_4x") {
                                    let _ = fs::rename(e.path(), &input);
                                    break;
                                }
                            }
                        }
                    }
                    if !input.exists() {
                        eprintln!("[preparer] {} — download FAILED", id);
                        continue;
                    }
                    eprintln!("[preparer] {} — download complete", id);
                }

                // The download must cover YouTube's duration — a truncated file would
                // otherwise sail through every later frame-count check.
                if expected_secs > 0.0 {
                    let got = probe_duration(&input);
                    if got < expected_secs * MIN_COMPLETE {
                        let n = attempts.entry(id.clone()).or_insert(0);
                        *n += 1;
                        eprintln!("[preparer] {} — ERROR: download is {:.0}s but YouTube reports {:.0}s — truncated (attempt {}/{}), discarding", id, got, expected_secs, n, MAX_DOWNLOAD_ATTEMPTS);
                        let _ = fs::remove_file(&input);
                        remove_partial_downloads(&work_dir);
                        if *n >= MAX_DOWNLOAD_ATTEMPTS {
                            eprintln!("[preparer] {} — giving up after {} attempts", id, n);
                            prepared.insert(id);
                        }
                        continue;
                    }
                }

                // Extract frames
                if count_frames(&fi_dir) == 0 {
                    eprintln!("[preparer] {} — extracting frames...", id);
                    let input_str = input.to_string_lossy().to_string();
                    let pattern = format!("{}/frame_%08d.png", fi_dir.display());
                    let _ = Command::new("ffmpeg")
                        .args(&["-i", &input_str, "-qscale:v", "2", &pattern,
                            "-loglevel", "warning", "-stats"])
                        .stdout(Stdio::inherit()).stderr(Stdio::inherit())
                        .status();

                    let n = count_frames(&fi_dir);
                    if n > 0 && expected_frames > 0 && (n as f64) < expected_frames as f64 * MIN_COMPLETE {
                        eprintln!("[preparer] {} — ERROR: extracted {} frames, expected ~{} — not handing off", id, n, expected_frames);
                        let _ = fs::remove_dir_all(&fi_dir);
                        continue;
                    }
                    if n > 0 {
                        eprintln!("[preparer] {} — extracted {} frames", id, n);
                        // Write total_frames back to JSON — gpu_scheduler waits for this
                        if let Ok(mut j) = serde_json::from_str::<serde_json::Value>(&content) {
                            j["total_frames"] = serde_json::json!(n);
                            let _ = fs::write(&json_path, serde_json::to_string_pretty(&j).unwrap_or_default());
                            eprintln!("[preparer] {} — wrote total_frames={} to JSON", id, n);
                        }
                    } else {
                        eprintln!("[preparer] {} — extraction FAILED", id);
                        continue;
                    }
                }

                prepared.insert(id);
            }
        }

        thread::sleep(Duration::from_secs(poll_secs));
    }
}

fn count_frames(dir: &Path) -> u64 {
    fs::read_dir(dir).into_iter().flatten()
        .filter_map(|e| e.ok())
        .filter(|e| {
            let n = e.file_name(); let s = n.to_string_lossy();
            s.starts_with("frame_") && s.ends_with(".png") && !s.contains(".tmp")
        })
        .count() as u64
}

fn get_free_disk_gb(path: &str) -> u64 {
    Command::new("df").args(&["--output=avail", "-BG", path])
        .output().ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines().last()
                .and_then(|l| l.trim().strip_suffix('G'))
                .and_then(|n| n.trim().parse::<u64>().ok())
        })
        .unwrap_or(0)
}

/// Container duration in seconds via ffprobe; 0.0 when unknown.
fn probe_duration(path: &Path) -> f64 {
    Command::new("ffprobe")
        .args(&["-v", "quiet", "-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(path)
        .output().ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok())
        .unwrap_or(0.0)
}

/// Remove leftovers of a failed yt-dlp run (per-format files, .part, .ytdl),
/// keeping frames and any upscaled output.
fn remove_partial_downloads(work_dir: &Path) {
    if let Ok(entries) = fs::read_dir(work_dir) {
        for e in entries.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().to_string();
            let is_media = n.ends_with(".mkv") || n.ends_with(".mp4") || n.ends_with(".webm")
                || n.ends_with(".m4a") || n.ends_with(".part") || n.ends_with(".ytdl");
            if is_media && !n.contains("_2x") && !n.contains("_4x") && e.path().is_file() {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}
