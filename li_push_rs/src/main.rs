//! li_push — Upload videos to LinkedIn via Videos API + Posts API
//!
//! Usage:
//!   First time (get token): li_push --auth
//!   Upload video:           li_push <video_file> --title "My Title"
//!   Friends only:           li_push <video_file> --title "My Title" --visibility CONNECTIONS
//!
//! Requires: client_id + client_secret in linkedin_credentials.json
//! Token saved to linkedin_token.json

mod twitter;

use base64::Engine;
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "li_push")]
struct Cli {
    /// Video file or YouTube URL to upload
    video_file: Option<String>,

    /// Video title/description (auto-fetched from YouTube if not provided)
    #[arg(long, short)]
    title: Option<String>,

    /// Video description for the LinkedIn post
    #[arg(long)]
    description: Option<String>,

    /// Download lower quality (max 1080p) if video exceeds 500MB
    #[arg(long)]
    low_quality: bool,

    /// Pass YouTube cookies from this browser to yt-dlp (e.g. chrome, brave,
    /// safari, firefox, edge). Off by default and best left off: signing in
    /// makes YouTube byte-cap the download and hides the HD formats. Use it
    /// only for videos that need auth (private, age-gated).
    #[arg(long)]
    cookies_from_browser: Option<String>,

    /// Visibility: PUBLIC or CONNECTIONS
    #[arg(long, default_value = "PUBLIC")]
    visibility: String,

    /// Run OAuth2 auth flow to get token
    #[arg(long)]
    auth: bool,

    /// Run the X / Twitter OAuth2 (PKCE) auth flow to get a token
    #[arg(long)]
    auth_twitter: bool,

    /// Also post the video to X / Twitter (in addition to LinkedIn)
    #[arg(long)]
    twitter: bool,

    /// Post ONLY to X / Twitter (skip LinkedIn)
    #[arg(long)]
    twitter_only: bool,

    /// X / Twitter credentials file (client_id + client_secret)
    #[arg(long, default_value = "twitter_credentials.json")]
    twitter_credentials: String,

    /// X / Twitter token file
    #[arg(long, default_value = "twitter_token.json")]
    twitter_token: String,

    /// Pick a random short Da Vaz video (Enhanced 4K, under 5 min) and upload
    #[arg(long)]
    random_short: bool,

    /// Don't git-pull the post logs before picking or commit+push them after posting
    #[arg(long)]
    no_log_sync: bool,

    /// For an explicitly named video over 30 min: post the first 29:50 to
    /// LinkedIn (linking the full video) instead of aborting. --random-short
    /// always trims; this opts a hand-picked video into the same behaviour.
    #[arg(long)]
    trim: bool,

    /// Post to LinkedIn again even though the video is already there: picks
    /// (and dedups) against the X log instead, so with --random-short --twitter
    /// it works through the videos still missing on X and gives each one a
    /// second LinkedIn post. Added 2026-12-17, once every video was on LinkedIn.
    #[arg(long)]
    repost: bool,

    /// Posting round N (N >= 2): a video is eligible until the X log holds it
    /// N times, so `--random-short --twitter --round 2` starts a second pass
    /// over every video on both platforms once each is on X once (all 274 were
    /// by 2026-12-31). Implies picking against the X log, like --repost.
    #[arg(long)]
    round: Option<usize>,

    /// List all previously uploaded videos
    #[arg(long)]
    list: bool,

    /// Show LinkedIn view/engagement stats for previously posted videos
    #[arg(long)]
    stats: bool,

    /// How many of the most recent posts --stats reports on (0 = all)
    #[arg(long, default_value = "10")]
    stats_limit: usize,

    /// Credentials file
    #[arg(long, default_value = "linkedin_credentials.json")]
    credentials: String,

    /// Token file
    #[arg(long, default_value = "linkedin_token.json")]
    token: String,
}

#[derive(Serialize, Deserialize)]
struct Credentials {
    client_id: String,
    client_secret: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct Token {
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    person_id: String,
    #[serde(default)]
    expires_in: u64,
}

const REDIRECT_URI: &str = "http://localhost:8092/callback";
const LINKEDIN_VERSION: &str = "202603";
/// The analytics endpoint is versioned separately from the upload calls above.
/// 202604 and later return `metricType` as a plain string and add the save /
/// click / follower metrics, so ask for a recent version here rather than
/// disturbing the version the working upload path is pinned to.
const LINKEDIN_ANALYTICS_VERSION: &str = "202608";

/// LinkedIn refuses a video longer than this.
const LINKEDIN_MAX_DURATION_SECS: f64 = 1800.0;

/// What an over-length video gets trimmed to. Ten seconds under the limit
/// because ffmpeg cuts on frame boundaries and `--force-keyframes-at-cuts`
/// can land a little past the requested mark — a file a few frames over 30:00
/// is refused at post creation, after the whole upload has already gone up.
const LINKEDIN_TRIM_SECS: u64 = 1790;

/// What an X-only post fetches of a video past LinkedIn's 30-minute ceiling.
/// `post_to_twitter` cuts to 118s anyway, so a little over two minutes is all
/// that is ever used — enough that the probe still sees ">120s" and labels the
/// post as an excerpt.
const TWITTER_ONLY_FETCH_SECS: u64 = 130;

/// LinkedIn refuses an upload above this. Also the budget `ensure_h264` encodes
/// against, so the H.264 re-encode cannot overshoot what the upload accepts.
const LINKEDIN_MAX_BYTES: u64 = 500 * 1024 * 1024;

fn find_file(name: &str) -> String {
    if Path::new(name).exists() {
        return name.to_string();
    }
    let home = env::var("HOME").unwrap_or_else(|_| "/root".to_string());
    let home_path = format!("{}/{}", home, name);
    if Path::new(&home_path).exists() {
        return home_path;
    }
    name.to_string()
}

fn load_credentials(path: &str) -> Result<Credentials, String> {
    let p = find_file(path);
    let data =
        fs::read_to_string(&p).map_err(|e| format!("Cannot read {}: {}", p, e))?;
    serde_json::from_str(&data).map_err(|e| format!("Invalid JSON in {}: {}", p, e))
}

fn load_token(path: &str) -> Result<Token, String> {
    let p = find_file(path);
    let data =
        fs::read_to_string(&p).map_err(|e| format!("Cannot read {}: {}", p, e))?;
    serde_json::from_str(&data).map_err(|e| format!("Invalid JSON in {}: {}", p, e))
}

fn save_token(path: &str, token: &Token) {
    let json = serde_json::to_string_pretty(token).expect("serialize token");
    fs::write(path, json).expect("write token");
}

/// Root of the old2new checkout, if li_push is being run from one: the
/// working directory when it looks like the repo, else the nearest ancestor of
/// the binary that carries a `.git`.
fn repo_root() -> Option<PathBuf> {
    if let Ok(cwd) = env::current_dir() {
        if cwd.join("csv/davaz_enhanced_list.csv").exists() && cwd.join(".git").exists() {
            return Some(cwd);
        }
    }
    let exe = env::current_exe().ok()?;
    exe.ancestors()
        .find(|a| a.join(".git").exists() && a.join("li_push_rs").exists())
        .map(|a| a.to_path_buf())
}

/// Where a post log lives. The logs are the dedup state — which videos are
/// already on LinkedIn / X — so they are kept in the repo (`logs/`) and pushed
/// after every post: a clone on another machine then continues where this one
/// stopped instead of re-posting everything. They used to sit in `$HOME`,
/// invisible to git; that location remains the fallback when the binary runs
/// outside a checkout.
fn log_path(name: &str) -> PathBuf {
    if let Some(root) = repo_root() {
        let dir = root.join("logs");
        if fs::create_dir_all(&dir).is_ok() {
            return dir.join(name);
        }
    }
    let home = env::var("HOME").unwrap_or_else(|_| "/root".to_string());
    PathBuf::from(home).join(name)
}

/// Run git in the checkout; true when it exited successfully.
fn git(root: &Path, args: &[&str]) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Fetch the logs another machine may have pushed, before picking a video.
/// Fast-forward only, and a failure is a warning: a stale log risks a duplicate
/// post, but refusing to post over a flaky network would be worse.
fn pull_logs() {
    if let Some(root) = repo_root() {
        if !git(&root, &["pull", "--ff-only", "--quiet"]) {
            eprintln!("WARNING: git pull failed — post logs may be behind another machine's.");
        }
    }
}

/// Commit and push the post logs, and nothing else: the pathspec keeps any
/// other work in the tree out of the commit.
fn push_logs(title: &str) {
    let Some(root) = repo_root() else { return };
    let files = ["logs/li_push_log.jsonl", "logs/li_push_twitter_log.jsonl"];
    let present: Vec<&str> = files.iter().copied().filter(|f| root.join(f).exists()).collect();
    if present.is_empty() {
        return;
    }
    let mut add = vec!["add", "--"];
    add.extend(&present);
    git(&root, &add);
    let msg = format!("li_push log: {}", title);
    let mut commit = vec!["commit", "--quiet", "-m", &msg, "--"];
    commit.extend(&present);
    if !git(&root, &commit) {
        // Nothing new to record (e.g. the post failed before logging).
        return;
    }
    if git(&root, &["push", "--quiet"]) {
        eprintln!("Post logs committed and pushed.");
    } else {
        eprintln!("WARNING: post logs committed but git push failed — push manually.");
    }
}

fn upload_log_path() -> PathBuf {
    log_path("li_push_log.jsonl")
}

/// Parse one CSV line into fields, honoring double-quoted fields that may
/// contain commas (RFC4180-style). A naive `split(',')` mis-parses titles
/// like `"ACCORDION LESSON, DPRK"` — the comma inside the quotes shifts every
/// later field, so the trailing `yes` marker lands in the wrong column and the
/// short becomes invisible to --random-short. Doubled quotes (`""`) are an
/// escaped literal quote.
fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else {
            match c {
                '"' => in_quotes = true,
                ',' => fields.push(std::mem::take(&mut cur)),
                _ => cur.push(c),
            }
        }
    }
    fields.push(cur);
    fields
}

/// Escape a post body for LinkedIn's "Little Text" commentary format.
///
/// The `commentary` field is not plain text: LinkedIn reserves
/// `\\ | { } @ [ ] ( ) < > # * _ ~` as markup and, when one appears
/// unescaped, silently renders only the text *before* it. The API still
/// answers 201/204, so nothing in the response reveals the loss. Observed
/// 2026-09-15 on the Thomas Davatz document post: a 2997-character body
/// displayed as the two words ahead of the first `(`. Every video post ever
/// made hit this too — the titles carry `(Enhanced 4K)`, so the feed showed
/// the title up to the parenthesis and dropped the `Original:` link entirely.
fn escape_commentary(text: &str) -> String {
    const RESERVED: &[char] = &[
        '\\', '|', '{', '}', '@', '[', ']', '(', ')', '<', '>', '#', '*', '_', '~',
    ];
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if RESERVED.contains(&c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn load_uploaded_ids() -> std::collections::HashSet<String> {
    let path = upload_log_path();
    let mut ids = std::collections::HashSet::new();
    if let Ok(data) = fs::read_to_string(&path) {
        for line in data.lines() {
            if let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) {
                if let Some(yt_id) = entry["youtube_id"].as_str() {
                    if !yt_id.is_empty() {
                        ids.insert(yt_id.to_string());
                    }
                }
            }
        }
    }
    ids
}

fn append_upload_log(youtube_id: &str, title: &str, post_id: &str, post_url: &str) {
    let path = upload_log_path();
    let entry = serde_json::json!({
        "youtube_id": youtube_id,
        "title": title,
        "post_id": post_id,
        "post_url": post_url,
        "timestamp": chrono_now(),
    });
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .expect("open upload log");
    use std::io::Write;
    writeln!(file, "{}", entry).expect("write upload log");
}

fn twitter_log_path() -> PathBuf {
    log_path("li_push_twitter_log.jsonl")
}

fn load_twitter_uploaded_ids() -> std::collections::HashSet<String> {
    let mut ids = std::collections::HashSet::new();
    if let Ok(data) = fs::read_to_string(twitter_log_path()) {
        for line in data.lines() {
            if let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) {
                if let Some(yt_id) = entry["youtube_id"].as_str() {
                    if !yt_id.is_empty() {
                        ids.insert(yt_id.to_string());
                    }
                }
            }
        }
    }
    ids
}

/// IDs the X log already holds at least `n` times — "done" for round `n`.
fn twitter_ids_posted_at_least(n: usize) -> std::collections::HashSet<String> {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    if let Ok(data) = fs::read_to_string(twitter_log_path()) {
        for line in data.lines() {
            if let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) {
                if let Some(yt_id) = entry["youtube_id"].as_str() {
                    if !yt_id.is_empty() {
                        *counts.entry(yt_id.to_string()).or_insert(0) += 1;
                    }
                }
            }
        }
    }
    counts.into_iter().filter(|(_, c)| *c >= n).map(|(id, _)| id).collect()
}

fn append_twitter_log(youtube_id: &str, title: &str, tweet_url: &str) {
    let path = twitter_log_path();
    let entry = serde_json::json!({
        "youtube_id": youtube_id,
        "title": title,
        "tweet_url": tweet_url,
        "timestamp": chrono_now(),
    });
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .expect("open twitter log");
    use std::io::Write;
    writeln!(file, "{}", entry).expect("write twitter log");
}

fn chrono_now() -> String {
    // Simple ISO timestamp without chrono dependency
    let output = std::process::Command::new("date")
        .args(["+%Y-%m-%dT%H:%M:%S"])
        .output()
        .ok();
    output
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn list_uploads() {
    let path = upload_log_path();
    if !path.exists() {
        eprintln!("No uploads yet.");
        return;
    }
    let data = fs::read_to_string(&path).unwrap_or_default();
    let mut count = 0;
    for line in data.lines() {
        if let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) {
            count += 1;
            eprintln!("{:3}. [{}] {} — {}",
                count,
                entry["youtube_id"].as_str().unwrap_or("-"),
                entry["title"].as_str().unwrap_or("?"),
                entry["post_url"].as_str().unwrap_or(""),
            );
        }
    }
    if count == 0 {
        eprintln!("No uploads yet.");
    } else {
        eprintln!("\nTotal: {} videos uploaded to LinkedIn", count);
    }
}

/// Extract YouTube video ID from a URL or return input if already an ID
fn extract_youtube_id(input: &str) -> Option<String> {
    if input.contains("youtube.com/watch") {
        input.split("v=").nth(1).and_then(|s| s.split('&').next()).map(|s| s.to_string())
    } else if input.contains("youtu.be/") {
        input.split("youtu.be/").nth(1).and_then(|s| s.split('?').next()).map(|s| s.to_string())
    } else if !input.contains('/') && !input.contains('.') && input.len() >= 8 && input.len() <= 15 {
        Some(input.to_string())
    } else {
        None
    }
}

/// Find YouTube URLs in free text (whitespace/bracket separated, trailing
/// punctuation trimmed).
fn find_youtube_urls(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | '[' | ']' | '"')) {
        let t = raw.trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'));
        if t.contains("youtube.com/watch") || t.contains("youtu.be/") {
            out.push(t.to_string());
        }
    }
    out
}

/// Extract the original-video link from a short's description. Prefers a URL on
/// a line mentioning "original"; otherwise the first YouTube URL that isn't the
/// short itself.
fn extract_original_link(description: &str, short_id: &str) -> Option<String> {
    for line in description.lines() {
        if line.to_lowercase().contains("original") {
            if let Some(url) = find_youtube_urls(line)
                .into_iter()
                .find(|u| extract_youtube_id(u).as_deref() != Some(short_id))
            {
                return Some(url);
            }
        }
    }
    find_youtube_urls(description)
        .into_iter()
        .find(|u| extract_youtube_id(u).as_deref() != Some(short_id))
}

/// Build a tweet caption: title, optionally with a link on a new line, capped to
/// the 280-character limit.
fn build_tweet_caption(title: &str, link: Option<&str>) -> String {
    match link {
        Some(l) if !l.is_empty() => {
            let suffix = format!("\n{}", l);
            let max_title = 280usize.saturating_sub(suffix.chars().count());
            let title_part = if title.chars().count() > max_title {
                format!("{}…", title.chars().take(max_title.saturating_sub(1)).collect::<String>())
            } else {
                title.to_string()
            };
            format!("{}{}", title_part, suffix)
        }
        _ => {
            if title.chars().count() > 280 {
                format!("{}…", title.chars().take(279).collect::<String>())
            } else {
                title.to_string()
            }
        }
    }
}

/// Duration of `path` in seconds via ffprobe, or None if ffprobe is missing or
/// the container carries no duration. Callers must treat None as "unknown", not
/// "short" — the X trim below only kicks in on a confirmed over-length video.
fn probe_duration_secs(path: &Path) -> Option<f64> {
    // Ask the container first, then the video stream. A remux — which is what
    // yt-dlp hands back after `--download-sections` — can leave `format=duration`
    // empty or "N/A", and a None there silently disables the bitrate budget in
    // ensure_h264, which is how a 1109 MB file once reached LinkedIn's 500 MB gate.
    for entries in ["format=duration", "stream=duration"] {
        let mut cmd = std::process::Command::new("ffprobe");
        cmd.args(["-v", "error"]);
        if entries.starts_with("stream") {
            cmd.args(["-select_streams", "v:0"]);
        }
        cmd.args([
            "-show_entries", entries,
            "-of", "default=noprint_wrappers=1:nokey=1",
        ]);
        cmd.arg(path);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                if let Some(d) = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .find_map(|l| l.trim().parse::<f64>().ok())
                {
                    if d > 0.0 {
                        return Some(d);
                    }
                }
            }
        }
    }
    None
}

/// Re-encode `path` to H.264 in place when it holds some other codec.
///
/// The download prefers VP9 because it fits far more resolution into the byte
/// allowance YouTube now enforces, but LinkedIn's transcoder expects H.264.
/// Resolution and frame rate are left untouched — this swaps the codec, it does
/// not reduce quality. X needs no help here: post_to_twitter transcodes its own
/// copy regardless of what it is handed.
fn ensure_h264(path: &Path) {
    let probe = std::process::Command::new("ffprobe")
        .args([
            "-v", "error",
            "-select_streams", "v:0",
            "-show_entries", "stream=codec_name",
            "-of", "default=nw=1:nk=1",
            path.to_str().unwrap_or_default(),
        ])
        .output();
    let codec = match &probe {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        // Without ffprobe we cannot tell what we have; uploading the file as-is is
        // safer than re-encoding something that may already be H.264.
        _ => return,
    };
    // H.264 that already fits is uploaded untouched. H.264 that does *not* fit
    // still goes through the budgeted encode below: the size guarantee must not
    // depend on which codec happened to arrive.
    let oversize_input = fs::metadata(path).map(|m| m.len() > LINKEDIN_MAX_BYTES).unwrap_or(false);
    if codec == "h264" && !oversize_input {
        return;
    }

    if codec == "h264" {
        eprintln!("H.264 download is over 500 MB — re-encoding within LinkedIn's budget...");
    } else {
        eprintln!("Converting {} video to H.264 for LinkedIn...", codec);
    }
    let converted = path.with_extension("h264.mp4");

    // CRF 18 alone can *inflate* the file well past what we downloaded: the VP9
    // source is already lossy (~3 Mbps on a 1080p60 rendition), and libx264
    // chasing near-transparency spends far more than that. Measured on
    // uoIxmJeb6Kg (8:12, 1080p60): 188.7 MiB in, 606 MB out — rejected by the
    // 500 MB gate that the *download* had comfortably passed. So cap the rate
    // at what LinkedIn will still accept. This is a bitrate ceiling at
    // unchanged resolution, not a --low-quality downgrade, and it only binds
    // when CRF 18 would have overshot the limit anyway.
    let duration = probe_duration_secs(path);
    let cap_args: Vec<String> = match duration {
        // linkedin_budget_bps reserves the audio track and a 5% margin.
        Some(d) if d > 1.0 => {
            let maxrate = linkedin_budget_bps(d);
            eprintln!(
                "  bitrate ceiling {:.0} kbit/s over {:.0}s",
                maxrate as f64 / 1000.0,
                d
            );
            vec![
                "-maxrate".into(), format!("{}", maxrate),
                "-bufsize".into(), format!("{}", maxrate * 2),
            ]
        }
        // Unknown duration: no budget can be computed, so leave CRF unconstrained
        // and let the oversize retry below catch an overshoot.
        _ => {
            eprintln!("  duration unknown — encoding without a bitrate ceiling");
            Vec::new()
        }
    };

    if !encode_h264(path, &converted, &cap_args) {
        eprintln!("WARNING: H.264 conversion failed; uploading the downloaded file as-is.");
        let _ = fs::remove_file(&converted);
        return;
    }

    // The ceiling is only as good as the duration it was computed from, and CRF
    // 18 without one can overshoot by more than 2x. Measure the real output and,
    // if it is still too big, re-encode against a hard target derived from the
    // *converted* file — whose duration ffprobe can always read, because ffmpeg
    // just wrote the container itself.
    let oversize = fs::metadata(&converted).map(|m| m.len() > LINKEDIN_MAX_BYTES).unwrap_or(false);
    if oversize {
        let d = probe_duration_secs(&converted).or(duration).unwrap_or(0.0);
        if d > 1.0 {
            let target = linkedin_budget_bps(d);
            eprintln!(
                "Converted file is still over 500 MB — re-encoding at {:.0} kbit/s.",
                target as f64 / 1000.0
            );
            let retry = path.with_extension("h264.capped.mp4");
            let hard_cap = vec![
                "-b:v".to_string(), format!("{}", target),
                "-maxrate".into(), format!("{}", target),
                "-bufsize".into(), format!("{}", target * 2),
            ];
            if encode_h264(&converted, &retry, &hard_cap) {
                let _ = fs::remove_file(&converted);
                let _ = fs::rename(&retry, path);
                return;
            }
            let _ = fs::remove_file(&retry);
        }
    }

    let _ = fs::rename(&converted, path);
}

/// Video bits per second that fit `secs` into LinkedIn's 500 MB ceiling.
///
/// The audio track is subtracted at its real rate: a flat 20 MB reserve was
/// too small once trimmed posts reached 29:50, where 128 kbit/s of AAC alone
/// is ~27 MB — 050c BORN to MOVE came out at 506 MB on 2026-09-29 even after
/// the hard -b:v retry. A 5% margin then absorbs container overhead and the
/// fact that a single-pass encode never lands exactly on its target.
fn linkedin_budget_bps(secs: f64) -> u64 {
    const AUDIO_BPS: f64 = 128_000.0;
    let total_bps = LINKEDIN_MAX_BYTES as f64 * 8.0 * 0.95 / secs;
    (total_bps - AUDIO_BPS).max(100_000.0) as u64
}

/// One libx264 pass from `src` to `dst` with `rate_args` controlling the size.
/// Returns whether `dst` was written.
fn encode_h264(src: &Path, dst: &Path, rate_args: &[String]) -> bool {
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args([
        "-y",
        "-i", src.to_str().unwrap_or_default(),
        "-c:v", "libx264",
        "-profile:v", "high",
        "-pix_fmt", "yuv420p",
        "-preset", "veryfast",
    ]);
    // A hard -b:v target replaces CRF; a ceiling alongside CRF only constrains it.
    if !rate_args.iter().any(|a| a == "-b:v") {
        cmd.args(["-crf", "18"]);
    }
    cmd.args(rate_args);
    cmd.args([
        "-c:a", "aac",
        "-b:a", "128k",
        "-movflags", "+faststart",
        dst.to_str().unwrap_or_default(),
    ]);
    matches!(cmd.output(), Ok(o) if o.status.success()) && dst.exists()
}

/// Metrics fetched per post. IMPRESSION is what the UI calls views;
/// MEMBERS_REACHED is the unique-viewer count behind it.
const STAT_METRICS: &[&str] = &["IMPRESSION", "MEMBERS_REACHED", "REACTION", "COMMENT"];

/// One lifetime metric total for a post, or for the member across all posts.
///
/// The API answers one metric per request, so a row is assembled from several
/// calls. A metric that errors comes back `None` and prints as "-" rather than
/// zero — "we could not read this" and "nobody did this" are different facts.
async fn fetch_metric(
    client: &reqwest::Client,
    access_token: &str,
    entity: Option<&str>,
    metric: &str,
) -> Option<i64> {
    // `q=entity` scopes to one post, `q=me` aggregates over the member's posts.
    // ugcPost URNs go in as `(ugc:<encoded urn>)`; the parens stay literal.
    let query = match entity {
        Some(urn) => format!(
            "q=entity&entity=(ugc:{})&queryType={}&aggregation=TOTAL",
            urlencoding::encode(urn),
            metric
        ),
        None => format!("q=me&queryType={}&aggregation=TOTAL", metric),
    };
    let resp = client
        .get(format!(
            "https://api.linkedin.com/rest/memberCreatorPostAnalytics?{}",
            query
        ))
        .header("Authorization", format!("Bearer {}", access_token))
        .header("LinkedIn-Version", LINKEDIN_ANALYTICS_VERSION)
        .header("X-Restli-Protocol-Version", "2.0.0")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: serde_json::Value = resp.json().await.ok()?;
    // A TOTAL query yields a single element; sum defensively in case it doesn't.
    let elements = body["elements"].as_array()?;
    Some(elements.iter().filter_map(|e| e["count"].as_i64()).sum())
}

/// Print view/engagement counts for posts recorded in the upload log.
async fn show_post_stats(access_token: &str, limit: usize) {
    let data = match fs::read_to_string(upload_log_path()) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Cannot read the upload log: {}", e);
            return;
        }
    };
    // Newest last in the log, so take from the end and flip back.
    let mut posts: Vec<(String, String)> = data
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|e| {
            let id = e["post_id"].as_str()?.to_string();
            if !id.starts_with("urn:li:") {
                return None;
            }
            Some((id, e["title"].as_str().unwrap_or("").to_string()))
        })
        .collect();
    let total_posts = posts.len();
    if limit > 0 && posts.len() > limit {
        posts = posts.split_off(total_posts - limit);
    }
    posts.reverse();

    let client = reqwest::Client::new();

    // One cheap call first: it doubles as a permission probe, so a missing
    // scope is reported once as such instead of as 40 unexplained dashes.
    match fetch_metric(&client, access_token, None, "IMPRESSION").await {
        Some(total) => println!("Lifetime impressions across all posts: {}\n", total),
        None => {
            eprintln!("Could not read analytics from LinkedIn.");
            eprintln!(
                "This needs the r_member_postAnalytics scope, which LinkedIn grants \
                 only to approved applications — it cannot be enabled from the app's \
                 Products tab. Apply via the Member Post Analytics form at \
                 developer.linkedin.com; once approved, add the scope back to the \
                 auth URL in auth_flow() and re-run `li_push --auth`."
            );
            eprintln!("Until then, per-post numbers are only in LinkedIn's own UI.");
            return;
        }
    }

    println!(
        "{:<44} {:>9} {:>9} {:>7} {:>8}",
        "POST", "VIEWS", "REACHED", "LIKES", "COMMENTS"
    );
    for (urn, title) in &posts {
        let mut counts = Vec::new();
        for metric in STAT_METRICS {
            counts.push(fetch_metric(&client, access_token, Some(urn), metric).await);
        }
        let cell = |v: &Option<i64>| match v {
            Some(n) => n.to_string(),
            None => "-".to_string(),
        };
        let short: String = title.chars().take(43).collect();
        println!(
            "{:<44} {:>9} {:>9} {:>7} {:>8}",
            short,
            cell(&counts[0]),
            cell(&counts[1]),
            cell(&counts[2]),
            cell(&counts[3])
        );
    }
    if limit > 0 && total_posts > limit {
        println!(
            "\n({} of {} posts — use --stats-limit 0 for all)",
            posts.len(),
            total_posts
        );
    }
}

#[tokio::main]
async fn main() {
    // Write PID file
    let pid = std::process::id();
    let pid_path = format!(
        "{}/li_push.pid",
        env::var("HOME").unwrap_or_else(|_| "/root".to_string())
    );
    fs::write(&pid_path, pid.to_string()).ok();

    let cli = Cli::parse();

    if cli.auth {
        auth_flow(&cli).await;
        return;
    }

    if cli.auth_twitter {
        let creds = twitter::load_credentials(&cli.twitter_credentials).unwrap_or_else(|e| {
            eprintln!("ERROR: {}", e);
            eprintln!("Create {} with:", cli.twitter_credentials);
            eprintln!(r#"  {{"client_id": "...", "client_secret": "..."}}"#);
            std::process::exit(1);
        });
        if let Err(e) = twitter::auth_flow(&creds, &cli.twitter_token).await {
            eprintln!("ERROR: {}", e);
            std::process::exit(1);
        }
        return;
    }

    if cli.list {
        list_uploads();
        return;
    }

    if cli.stats {
        let token = match load_token(&cli.token) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("ERROR: {}", e);
                eprintln!("Run `li_push --auth` first.");
                std::process::exit(1);
            }
        };
        let creds = load_credentials(&cli.credentials).unwrap_or_else(|e| {
            eprintln!("ERROR: {}", e);
            std::process::exit(1);
        });
        let token = refresh_token(&creds, &token, &cli.token).await;
        show_post_stats(&token.access_token, cli.stats_limit).await;
        return;
    }

    let do_twitter = cli.twitter || cli.twitter_only;
    let do_linkedin = !cli.twitter_only;

    // The post logs live in the repo so another machine can carry on; make
    // sure we have that machine's latest entries before deciding what is new.
    if !cli.no_log_sync {
        pull_logs();
    }

    // Dedup set: in twitter-only mode dedup against the X log, otherwise the
    // LinkedIn log (the primary gate for the combined / LinkedIn-only flows).
    let uploaded_ids = if let Some(n) = cli.round {
        twitter_ids_posted_at_least(n.max(1))
    } else if cli.twitter_only || cli.repost {
        load_twitter_uploaded_ids()
    } else {
        load_uploaded_ids()
    };

    // Link to the original (pre-enhancement) video, surfaced on every post.
    // Source order: CSV "Original" column (--random-short) → the short's
    // YouTube description.
    let mut original_link: Option<String> = None;

    // Set when the picked video is longer than LinkedIn accepts: the download
    // is cut to `LINKEDIN_TRIM_SECS` and the commentary says so, pointing at
    // the full Enhanced 4K upload for the rest.
    let mut trim_secs: Option<u64> = None;
    let mut full_video_link: Option<String> = None;
    // The CSV's duration for a --random-short pick, checked against YouTube's
    // own figure once the metadata is in (see the sanity check there).
    let mut csv_duration: Option<u64> = None;

    // --random-short: pick a random Enhanced 4K short from CSV
    let video_input = if cli.random_short {
        // Read shorts from csv/davaz_enhanced_list.csv
        let csv_path = {
            // Look in CWD first, then next to the binary
            let cwd_path = PathBuf::from("csv/davaz_enhanced_list.csv");
            if cwd_path.exists() {
                cwd_path
            } else {
                let exe_dir = env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                    .unwrap_or_default();
                exe_dir.join("../../csv/davaz_enhanced_list.csv")
            }
        };

        let csv_data = fs::read_to_string(&csv_path).unwrap_or_else(|e| {
            eprintln!("ERROR: Cannot read {}: {}", csv_path.display(), e);
            eprintln!("Run from the old2new directory.");
            std::process::exit(1);
        });

        // Parse CSV: Title,Original,Enhanced 4K,Duration (s),Short
        // Helper: pull the YouTube video ID out of an Enhanced 4K URL field.
        let id_of = |enhanced_url: &str| -> String {
            enhanced_url
                .split("v=").nth(1)
                .and_then(|s| s.split('&').next())
                .unwrap_or("")
                .to_string()
        };

        // Optional 6th column "Status": rows marked `unavailable` (video removed,
        // private or taken down on YouTube) stay in the CSV for the record but
        // are never picked — they failed every draw until marked (2026-12-02).
        let is_unavailable = |fields: &[String]| -> bool {
            fields.get(5).map_or(false, |s| s.trim().eq_ignore_ascii_case("unavailable"))
        };

        // First pass: collect the IDs of every NON-short (full-length) row.
        // Some short rows in the CSV mistakenly reuse a full video's ID (the
        // "the OTHER EYE" / "🌝oo🌚" bug — a 15s short pointing at a 30-min,
        // 1.4 GB upload that can never fit LinkedIn's 500 MB limit). Skip any
        // short whose Enhanced ID is also a full-length row so the picker
        // never hands us an unpostable entry, even if the CSV regresses.
        let mut full_video_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        for line in csv_data.lines().skip(1) {
            let fields = parse_csv_line(line);
            if fields.len() >= 5 && fields[4].trim() != "yes" {
                let id = id_of(&fields[2]);
                if !id.is_empty() {
                    full_video_ids.insert(id);
                }
            }
        }

        let mut candidates: Vec<(String, String, u64, String)> = Vec::new(); // (id, title, duration, original_url)
        for line in csv_data.lines().skip(1) {
            let fields = parse_csv_line(line);
            if fields.len() >= 5 && fields[4].trim() == "yes" && !is_unavailable(&fields) {
                let title = fields[0].to_string();
                let original_url = fields[1].trim().to_string();
                let duration: u64 = fields[3].trim().parse().unwrap_or(0);
                let id = id_of(&fields[2]);

                if id.is_empty() || uploaded_ids.contains(&id) {
                    continue;
                }
                if full_video_ids.contains(&id) {
                    eprintln!(
                        "Skipping '{}' ({}): Enhanced ID {} is a full-length video, not a real short",
                        title.trim(), id, id
                    );
                    continue;
                }
                candidates.push((id, title, duration, original_url));
            }
        }

        // Shorts exhausted → fall back to the full-length Enhanced 4K videos.
        // There are far more of those than shorts, and most run past LinkedIn's
        // 30-minute ceiling; those are posted as the first 30 minutes with the
        // full video linked, rather than skipped.
        let picked_short = !candidates.is_empty();
        if !picked_short {
            eprintln!(
                "All shorts already uploaded — falling back to full-length videos."
            );
            for line in csv_data.lines().skip(1) {
                let fields = parse_csv_line(line);
                if fields.len() >= 5 && fields[4].trim() != "yes" && !is_unavailable(&fields) {
                    let id = id_of(&fields[2]);
                    if id.is_empty() || uploaded_ids.contains(&id) {
                        continue;
                    }
                    candidates.push((
                        id,
                        fields[0].to_string(),
                        fields[3].trim().parse().unwrap_or(0),
                        fields[1].trim().to_string(),
                    ));
                }
            }
        }

        if candidates.is_empty() {
            eprintln!("All {} videos already uploaded to LinkedIn!", uploaded_ids.len());
            std::process::exit(0);
        }

        // Pick random. subsec_nanos() alone was a weak seed — low-resolution
        // clocks and modulo bias made it land on the same index run after run.
        // Mix the full nanosecond count with the PID through splitmix64 for a
        // well-distributed index across separate process invocations.
        let idx = {
            use std::time::SystemTime;
            let nanos = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64;
            let mut z = nanos ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            (z % candidates.len() as u64) as usize
        };
        let (id, title, duration, original_url) = &candidates[idx];
        eprintln!("Selected: {} — {} ({}s)", id, title, duration);
        eprintln!(
            "({} {} available, {} already uploaded)",
            candidates.len(),
            if picked_short { "shorts" } else { "full-length videos" },
            uploaded_ids.len()
        );
        if !original_url.is_empty() {
            eprintln!("Original video: {}", original_url);
            original_link = Some(original_url.clone());
        }
        let enhanced_url = format!("https://www.youtube.com/watch?v={}", id);
        if *duration > 0 {
            csv_duration = Some(*duration);
        }
        // The CSV duration is the pre-flight signal; the metadata check below
        // arms the trim as well, so a missing or stale CSV value still works.
        if *duration as f64 > LINKEDIN_MAX_DURATION_SECS {
            trim_secs = Some(LINKEDIN_TRIM_SECS);
            full_video_link = Some(enhanced_url.clone());
        }
        enhanced_url
    } else {
        match &cli.video_file {
            Some(f) => f.clone(),
            None => {
                eprintln!("ERROR: <video_file> or YouTube URL required (or use --auth/--random-short)");
                std::process::exit(1);
            }
        }
    };

    // Check if input is a YouTube URL or video ID
    let video_input = if !video_input.contains('/') && !video_input.contains('.') && video_input.len() >= 8 && video_input.len() <= 15 {
        format!("https://www.youtube.com/watch?v={}", video_input)
    } else {
        video_input
    };

    // Duplicate check for YouTube videos
    if let Some(yt_id) = extract_youtube_id(&video_input) {
        if uploaded_ids.contains(&yt_id) {
            eprintln!("SKIP: {} already uploaded to LinkedIn. See logs/li_push_log.jsonl", yt_id);
            std::process::exit(0);
        }
    }
    let is_youtube = video_input.contains("youtube.com/") || video_input.contains("youtu.be/");
    let mut yt_title = String::new();
    let mut yt_description = String::new();
    let mut temp_file: Option<PathBuf> = None;
    let mut yt_meta_ref: Option<serde_json::Value> = None;

    let video_path = if is_youtube {
        eprintln!("Downloading from YouTube: {}", video_input);

        // Downloading signed-out is deliberate. YouTube meters the HD byte allowance
        // per *session*, so a logged-in download dies with a 403 partway through
        // (measured 2026-08-20: it stalled at ~9.6 MB), while the same video signed
        // out completes. Cookies also make yt-dlp >= 2026.08.19 skip the player
        // clients that still serve HD, leaving only storyboards. So only send them
        // when explicitly asked for.
        let cookie_browser = cli.cookies_from_browser.clone();
        match &cookie_browser {
            Some(browser) => eprintln!(
                "Using {} cookies for yt-dlp (NB: signed-in downloads are byte-capped)",
                browser
            ),
            None => eprintln!("Downloading signed-out (avoids YouTube's per-session byte cap)"),
        }

        // The format string is needed twice: once so the size pre-check below
        // measures the rendition we will actually fetch, and again for the
        // download itself. Rationale for the string is at the download call.
        let format_arg = if cli.low_quality {
            "bestvideo[vcodec^=vp9][height<=720]+bestaudio[ext=m4a]/bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/best[height<=720]"
        } else {
            "bestvideo[vcodec^=vp9][height<=1080]+bestaudio[ext=m4a]/bestvideo[height<=1080][ext=mp4]+bestaudio[ext=m4a]/best[height<=1080]/best"
        };

        // Fetch metadata first (title, description). Pass the download format
        // string: without it yt-dlp reports filesize_approx for its OWN default
        // pick (bestvideo+bestaudio = the 4K rendition on these Enhanced 4K
        // uploads), so the 500 MB gate below rejected videos that download
        // fine. Measured on 0m3zbyA2mvA: 578.6 MB reported by the default pick
        // vs 90.0 MB for formats 248+140, which is what actually gets fetched.
        let mut meta_cmd = std::process::Command::new("yt-dlp");
        meta_cmd.args(["--dump-json", "--no-download", "-f", format_arg]);
        if let Some(browser) = &cookie_browser {
            meta_cmd.args(["--cookies-from-browser", browser]);
        }
        meta_cmd.arg(&video_input);
        let meta_output = meta_cmd
            .output()
            .expect("yt-dlp not found. Install with: brew install yt-dlp");

        if meta_output.status.success() {
            if let Ok(yt_meta) = serde_json::from_slice::<serde_json::Value>(&meta_output.stdout) {
                yt_title = yt_meta["title"].as_str().unwrap_or("").to_string();
                yt_description = yt_meta["description"].as_str().unwrap_or("").to_string();
                eprintln!("YouTube title: {}", yt_title);
                yt_meta_ref = Some(yt_meta.clone());

                // Check duration (LinkedIn max 30 min). In --random-short the
                // long-video fallback would otherwise abort on nearly every
                // pick, so trim there instead of failing; a video named
                // explicitly on the command line still errors, because
                // silently posting a fraction of what was asked for would be
                // the wrong surprise.
                if let Some(duration) = yt_meta["duration"].as_f64() {
                    // A CSV row can point at the wrong upload: on 2026-11-04 the
                    // 830s "Pick and Pen" row carried _j7GCIgrCIU, a duplicate
                    // upload of the 15s short, and that short was posted to
                    // both platforms as if it were the film. Stale CSV
                    // durations exist too (gY_wU9Pj8ts: 1291s listed, 820s
                    // served, posted correctly), so only a gross mismatch —
                    // under half the listed length — aborts.
                    if let Some(listed) = csv_duration {
                        if duration < listed as f64 * 0.5 {
                            eprintln!(
                                "ERROR: YouTube reports {:.0}s for {}, but the CSV lists {}s — \
                                 the row in csv/davaz_enhanced_list.csv probably points at the \
                                 wrong upload. Not posting.",
                                duration, video_input, listed
                            );
                            std::process::exit(1);
                        }
                    }
                    if duration > LINKEDIN_MAX_DURATION_SECS {
                        // --trim opts an explicitly named video into the same
                        // behaviour, e.g. an age-gated pick that --random-short
                        // could not fetch signed-out and that is retried by ID
                        // with --cookies-from-browser.
                        if cli.random_short || cli.trim {
                            eprintln!(
                                "Video is {:.0}s ({:.1} min) — over LinkedIn's 30-minute cap; \
                                 posting the first {}s and linking the full video.",
                                duration, duration / 60.0, LINKEDIN_TRIM_SECS
                            );
                            trim_secs = Some(LINKEDIN_TRIM_SECS);
                            if full_video_link.is_none() {
                                full_video_link = yt_meta["webpage_url"]
                                    .as_str()
                                    .map(|u| u.to_string())
                                    .or_else(|| Some(video_input.clone()));
                            }
                        } else if cli.twitter_only {
                            // Nothing goes to LinkedIn, so its ceiling does not
                            // apply; X gets the first two minutes regardless.
                            eprintln!(
                                "Video is {:.0}s ({:.1} min) — X-only post, fetching just the first {}s.",
                                duration, duration / 60.0, TWITTER_ONLY_FETCH_SECS
                            );
                            trim_secs = Some(TWITTER_ONLY_FETCH_SECS);
                        } else {
                            eprintln!("ERROR: Video is {:.0}s ({:.1} min) — LinkedIn max is 30 minutes",
                                duration, duration / 60.0);
                            std::process::exit(1);
                        }
                    }
                }
            }
        }

        // The estimated size is informational only. ensure_h264 re-encodes any
        // download over 500 MB at a bitrate sized to fit (duration is already
        // capped at 30 min above), and the post-download check measures the
        // real file. Aborting here rejected videos that would have posted fine
        // (2026-10-23: 060b LAZAC ÉS MACKO, ~721 MB estimated at 1080p).
        // A trimmed fetch pulls only the first half hour, so the whole-video
        // estimate is meaningless there and is not even printed.
        if trim_secs.is_none() {
            if let Some(filesize) = yt_meta_ref.as_ref()
                .and_then(|m| m["filesize_approx"].as_f64().or_else(|| m["filesize"].as_f64()))
            {
                if filesize > LINKEDIN_MAX_BYTES as f64 {
                    eprintln!("Note: video is ~{:.0} MB before conversion; it will be re-encoded to fit LinkedIn's 500 MB",
                        filesize / (1024.0 * 1024.0));
                }
            }
        }

        // Download video to temp file
        let tmp_dir = env::temp_dir();
        let tmp_path = tmp_dir.join("li_push_yt_download.mp4");
        // Clear leftovers from a run that died before its cleanup — e.g. a
        // finished 466 MB download whose LinkedIn upload then failed with 401.
        // yt-dlp tripped over that stale file on the next run (2026-10-19) and
        // aborted with "No such file or directory: ….mp4.part", although
        // --force-overwrites was set. Removing every li_push_yt_download.*
        // first makes each run start from a clean slate.
        if let Ok(entries) = fs::read_dir(&tmp_dir) {
            for e in entries.flatten() {
                if e.file_name().to_string_lossy().starts_with("li_push_yt_download") {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        eprintln!("Downloading best quality...");
        // YouTube now enforces a per-IP byte allowance per download and 403s the
        // moment it is exceeded — chunking, rate limiting and resuming all fail
        // identically once the stream is bigger than the allowance. So the smallest
        // stream that still carries the target resolution is the one most likely to
        // finish. VP9 (webm) holds the same 1080p in roughly half the bytes of AVC
        // (e.g. 18.5 MB vs 36.2 MB), so prefer it, with mp4 kept as the fallback.
        // Capping at 1080p costs nothing here: LinkedIn tops out around 1080p and
        // post_to_twitter downscales to <=1280 anyway, so a 4K rendition would only
        // spend bytes that both platforms immediately throw away.
        let mut dl_cmd = std::process::Command::new("yt-dlp");
        dl_cmd.args([
            "-f", format_arg,
            "--merge-output-format", "mp4",
            "-o", tmp_path.to_str().unwrap(),
            "--force-overwrites",
            "--no-playlist",
        ]);
        // No player_client override: yt-dlp's defaults are the working path again as
        // of 2026.08.19, which dropped the rate-limited android_vr client. Forcing
        // mweb (the workaround for older yt-dlp) now yields storyboards only. The
        // bgutil PO-token provider is still worth having installed — the default
        // clients pick it up on their own to unlock the HD formats.
        if let Some(browser) = &cookie_browser {
            dl_cmd.args(["--cookies-from-browser", browser]);
        }
        // Fetch only the part that will be posted. Downloading the whole file
        // and cutting afterwards would spend bytes against YouTube's per-IP
        // allowance for footage that is thrown away immediately.
        //
        // No --force-keyframes-at-cuts: it makes yt-dlp re-encode the section
        // itself (libx264 CRF 23, preset medium), so the file arrived already
        // H.264, ensure_h264 skipped it, and nothing enforced the 500 MB budget
        // — 663 MB and 1109 MB rejections on 2026-09-25/28. The cut starts at 0,
        // where there is always a keyframe, so a stream copy is exact there and
        // lands on a packet boundary at the end, which is all we need.
        let section;
        if let Some(secs) = trim_secs {
            section = format!("*0-{}", secs);
            dl_cmd.args(["--download-sections", &section]);
        }
        dl_cmd.arg(&video_input);
        let dl_status = dl_cmd.status().expect("yt-dlp failed");

        if !dl_status.success() {
            eprintln!("ERROR: yt-dlp download failed");
            std::process::exit(1);
        }

        // The VP9 stream preferred above downloads in half the bytes but LinkedIn
        // expects H.264, so convert when that is what we actually got.
        ensure_h264(&tmp_path);

        // Refuse a download that came back much shorter than YouTube says it
        // should be (a stream cut off mid-way still exits 0 and would be
        // posted as a fragment). Expected = YouTube's duration, or the trim
        // target when only a section was fetched. The slack absorbs packet-
        // boundary cuts and rounding.
        let meta_secs = yt_meta_ref.as_ref().and_then(|m| m["duration"].as_f64());
        let expected = match (meta_secs, trim_secs) {
            (Some(d), Some(t)) => Some(d.min(t as f64)),
            (Some(d), None) => Some(d),
            (None, Some(t)) => Some(t as f64),
            (None, None) => None,
        };
        if let (Some(exp), Some(got)) = (expected, probe_duration_secs(&tmp_path)) {
            if got < exp * 0.9 - 2.0 {
                eprintln!(
                    "ERROR: downloaded file is {:.0}s but {:.0}s was expected — \
                     the download was cut short. Not posting.",
                    got, exp
                );
                let _ = fs::remove_file(&tmp_path);
                std::process::exit(1);
            }
        }

        // Verify file size after download
        if let Ok(fmeta) = fs::metadata(&tmp_path) {
            let size_mb = fmeta.len() as f64 / (1024.0 * 1024.0);
            if fmeta.len() > LINKEDIN_MAX_BYTES {
                eprintln!("ERROR: Downloaded file is {:.0} MB — LinkedIn max is 500 MB", size_mb);
                eprintln!("Use --low-quality to download a smaller format");
                let _ = fs::remove_file(&tmp_path);
                std::process::exit(1);
            }
            eprintln!("Downloaded: {:.1} MB", size_mb);
        }

        temp_file = Some(tmp_path.clone());
        tmp_path
    } else {
        let p = PathBuf::from(&video_input);
        if !p.exists() {
            eprintln!("ERROR: File not found: {}", video_input);
            std::process::exit(1);
        }
        p
    };

    // A video named by ID never went through the --random-short CSV pass, but
    // it may still be a CSV row: take its Original column, so a hand-picked
    // post credits the original exactly like a random one.
    if original_link.is_none() {
        if let Some(id) = extract_youtube_id(&video_input) {
            if let Ok(csv_data) = fs::read_to_string("csv/davaz_enhanced_list.csv") {
                for line in csv_data.lines().skip(1) {
                    let f = parse_csv_line(line);
                    if f.len() >= 3 && f[2].contains(&format!("v={}", id)) && !f[1].trim().is_empty() {
                        original_link = Some(f[1].trim().to_string());
                        eprintln!("Original video (from CSV): {}", f[1].trim());
                        break;
                    }
                }
            }
        }
    }

    // Fallback: if we don't have the original link from the CSV, look for it in
    // the short's YouTube description (create_short appends "Original: <url>").
    if original_link.is_none() && !yt_description.is_empty() {
        let short_id = extract_youtube_id(&video_input).unwrap_or_default();
        original_link = extract_original_link(&yt_description, &short_id);
        if let Some(ref l) = original_link {
            eprintln!("Original video (from description): {}", l);
        }
    }

    let file_size = fs::metadata(&video_path).expect("stat file").len();
    let file_size_mb = file_size as f64 / (1024.0 * 1024.0);

    // Title priority: --title flag > YouTube title > filename
    let title = cli.title.clone().unwrap_or_else(|| {
        if !yt_title.is_empty() {
            yt_title.clone()
        } else {
            video_path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        }
    });

    // Description: --description flag > YouTube description > title
    let description = cli.description.clone().unwrap_or_else(|| {
        if !yt_description.is_empty() {
            // Truncate to first 1000 chars for LinkedIn
            yt_description.chars().take(1000).collect()
        } else {
            title.clone()
        }
    });

    let visibility = match cli.visibility.to_uppercase().as_str() {
        "CONNECTIONS" | "FRIENDS" => "CONNECTIONS",
        _ => "PUBLIC",
    };

    eprintln!("Uploading: {} ({:.1} MB)", video_path.display(), file_size_mb);
    eprintln!("Title: {}", title);

    if do_linkedin {
        upload_to_linkedin(
            &cli,
            &video_path,
            &video_input,
            &title,
            &description,
            visibility,
            file_size,
            file_size_mb,
            original_link.as_deref(),
            if trim_secs.is_some() { full_video_link.as_deref() } else { None },
        )
        .await;
    }

    if do_twitter {
        post_to_twitter(&cli, &video_path, &video_input, &title, original_link.as_deref()).await;
    }

    // Clean up temp file if downloaded from YouTube
    if let Some(tmp) = temp_file {
        let _ = fs::remove_file(&tmp);
        eprintln!("Cleaned up temp file: {}", tmp.display());
    }

    if !cli.no_log_sync {
        push_logs(&title);
    }
}

#[allow(clippy::too_many_arguments)]
async fn upload_to_linkedin(
    cli: &Cli,
    video_path: &Path,
    video_input: &str,
    title: &str,
    description: &str,
    visibility: &str,
    file_size: u64,
    file_size_mb: f64,
    original_link: Option<&str>,
    // Set when the upload is only the first LINKEDIN_TRIM_SECS of a longer
    // video: the Enhanced 4K upload carrying the rest.
    trimmed_full_link: Option<&str>,
) {
    let creds = load_credentials(&cli.credentials).unwrap_or_else(|e| {
        eprintln!("ERROR: {}", e);
        std::process::exit(1);
    });

    let token = load_token(&cli.token).unwrap_or_else(|e| {
        eprintln!("ERROR: {}. Run 'li_push --auth' first.", e);
        std::process::exit(1);
    });

    if token.person_id.is_empty() {
        eprintln!("ERROR: No person_id in token file. Run 'li_push --auth' first.");
        std::process::exit(1);
    }

    // Refresh token if we have a refresh_token
    let token = refresh_token(&creds, &token, &cli.token).await;

    eprintln!("Visibility: {}", visibility);

    let client = reqwest::Client::new();
    let owner = format!("urn:li:person:{}", token.person_id);

    // Step 1: Initialize Upload
    eprintln!("Initializing upload...");
    let init_body = serde_json::json!({
        "initializeUploadRequest": {
            "owner": owner,
            "fileSizeBytes": file_size,
            "uploadCaptions": false,
            "uploadThumbnail": false
        }
    });

    let init_resp = client
        .post("https://api.linkedin.com/rest/videos?action=initializeUpload")
        .header("Authorization", format!("Bearer {}", token.access_token))
        .header("Content-Type", "application/json")
        .header("LinkedIn-Version", LINKEDIN_VERSION)
        .header("X-Restli-Protocol-Version", "2.0.0")
        .json(&init_body)
        .send()
        .await
        .expect("init request failed");

    let init_status = init_resp.status();
    let init_text = init_resp.text().await.expect("read init response");

    if !init_status.is_success() {
        eprintln!(
            "ERROR: Initialize upload failed ({}): {}",
            init_status, init_text
        );
        std::process::exit(1);
    }

    let init_data: serde_json::Value = serde_json::from_str(&init_text).unwrap_or_else(|e| {
        eprintln!(
            "ERROR: Failed to parse init response: {}\n{}",
            e, init_text
        );
        std::process::exit(1);
    });

    let value = &init_data["value"];
    let video_urn = value["video"]
        .as_str()
        .expect("no video URN in response")
        .to_string();
    let upload_token = value["uploadToken"]
        .as_str()
        .unwrap_or("")
        .to_string();

    let upload_instructions = value["uploadInstructions"]
        .as_array()
        .expect("no uploadInstructions in response");

    let total_chunks = upload_instructions.len();
    eprintln!(
        "Video URN: {}\nUpload chunks: {}",
        video_urn, total_chunks
    );

    // Step 2: Upload chunks
    let mut file = fs::File::open(&video_path).expect("open file");
    let mut etags: Vec<String> = Vec::new();

    for (i, instruction) in upload_instructions.iter().enumerate() {
        let upload_url = instruction["uploadUrl"]
            .as_str()
            .expect("no uploadUrl in instruction");
        let first_byte = instruction["firstByte"].as_u64().unwrap_or(0);
        let last_byte = instruction["lastByte"].as_u64().unwrap_or(0);
        let chunk_len = last_byte - first_byte + 1;

        file.seek(SeekFrom::Start(first_byte)).expect("seek file");
        let mut buf = vec![0u8; chunk_len as usize];
        file.read_exact(&mut buf).expect("read chunk");

        let pct = (i + 1) * 100 / total_chunks;
        eprint!(
            "\rUploading: {}% (chunk {}/{}, {:.1} MB)    ",
            pct,
            i + 1,
            total_chunks,
            chunk_len as f64 / (1024.0 * 1024.0)
        );

        // A dropped connection on one PUT used to panic and throw away the
        // whole upload (chunk 67 of 104 on 2026-10-08, "Broken pipe"). Each
        // chunk is an idempotent PUT to its own URL, so resend it instead.
        let mut attempt = 1;
        let resp = loop {
            match client
                .put(upload_url)
                .header("Content-Type", "application/octet-stream")
                .body(buf.clone())
                .send()
                .await
            {
                Ok(r) => break r,
                Err(e) if attempt < 4 => {
                    eprintln!(
                        "\nWARNING: chunk {} transport error (attempt {}/4): {} — retrying",
                        i + 1, attempt, e
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(5 * attempt)).await;
                    attempt += 1;
                }
                Err(e) => {
                    eprintln!("\nERROR: chunk {} upload failed after 4 attempts: {}", i + 1, e);
                    std::process::exit(1);
                }
            }
        };

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            eprintln!("\nERROR: Chunk {} failed ({}): {}", i, status, body);
            std::process::exit(1);
        }

        // Extract ETag from response headers
        let etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .trim_matches('"')
            .to_string();

        if etag.is_empty() {
            eprintln!("\nWARNING: No ETag for chunk {}", i);
        }
        etags.push(etag);
    }
    eprintln!("\nAll {} chunks uploaded.", total_chunks);

    // Step 3: Finalize Upload
    eprintln!("Finalizing upload...");
    let finalize_body = serde_json::json!({
        "finalizeUploadRequest": {
            "video": video_urn,
            "uploadToken": upload_token,
            "uploadedPartIds": etags
        }
    });

    let finalize_resp = client
        .post("https://api.linkedin.com/rest/videos?action=finalizeUpload")
        .header("Authorization", format!("Bearer {}", token.access_token))
        .header("Content-Type", "application/json")
        .header("LinkedIn-Version", LINKEDIN_VERSION)
        .header("X-Restli-Protocol-Version", "2.0.0")
        .json(&finalize_body)
        .send()
        .await
        .expect("finalize request failed");

    let finalize_status = finalize_resp.status();
    let finalize_text = finalize_resp.text().await.unwrap_or_default();

    if !finalize_status.is_success() {
        eprintln!(
            "ERROR: Finalize upload failed ({}): {}",
            finalize_status, finalize_text
        );
        std::process::exit(1);
    }
    eprintln!("Upload finalized.");

    // Step 4: Create Post
    eprintln!("Creating LinkedIn post...");
    // Surface the original-video link in the post text.
    let mut body = description.to_string();
    // A trimmed post promises the rest of the very footage just watched, so
    // "full video" has to point at the Enhanced 4K upload, not at the
    // pre-enhancement original — that is a different, lower-quality edit. The
    // original is still credited on its own line below.
    if let Some(full) = trimmed_full_link {
        if !full.is_empty() && !body.contains(full) {
            body.push_str(&format!(
                "\n\nFirst {} minutes — full video: {}",
                LINKEDIN_TRIM_SECS / 60,
                full
            ));
        }
    }
    if let Some(link) = original_link {
        if !link.is_empty() && !body.contains(link) {
            body.push_str(&format!("\n\nOriginal: {}", link));
        }
    }
    let commentary = escape_commentary(&body);
    let post_body = serde_json::json!({
        "author": owner,
        "commentary": commentary,
        "visibility": visibility,
        "distribution": {
            "feedDistribution": "MAIN_FEED",
            "targetEntities": [],
            "thirdPartyDistributionChannels": []
        },
        "content": {
            "media": {
                "title": title,
                "id": video_urn
            }
        },
        "lifecycleState": "PUBLISHED",
        "isReshareDisabledByAuthor": false
    });

    let post_resp = client
        .post("https://api.linkedin.com/rest/posts")
        .header("Authorization", format!("Bearer {}", token.access_token))
        .header("Content-Type", "application/json")
        .header("LinkedIn-Version", LINKEDIN_VERSION)
        .header("X-Restli-Protocol-Version", "2.0.0")
        .json(&post_body)
        .send()
        .await
        .expect("create post failed");

    let post_status = post_resp.status();
    let post_headers = post_resp.headers().clone();
    let post_text = post_resp.text().await.unwrap_or_default();

    if !post_status.is_success() {
        eprintln!(
            "ERROR: Create post failed ({}): {}",
            post_status, post_text
        );
        std::process::exit(1);
    }

    // LinkedIn returns the post URN in the x-restli-id header
    let post_id = post_headers
        .get("x-restli-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("(unknown)");

    // Build post URL from URN: urn:li:share:123456 -> https://www.linkedin.com/feed/update/urn:li:share:123456/
    let post_url = format!("https://www.linkedin.com/feed/update/{}/", post_id);

    // Log the upload
    let yt_id = extract_youtube_id(video_input).unwrap_or_default();
    append_upload_log(&yt_id, title, post_id, &post_url);

    eprintln!("Video published to LinkedIn!");
    eprintln!("  Post ID: {}", post_id);
    eprintln!("  URL: {}", post_url);
    eprintln!("  Title: {}", title);
    eprintln!("  Size: {:.1} MB", file_size_mb);
    eprintln!("  Visibility: {}", visibility);
}

async fn post_to_twitter(
    cli: &Cli,
    video_path: &Path,
    video_input: &str,
    title: &str,
    original_link: Option<&str>,
) {
    let creds = twitter::load_credentials(&cli.twitter_credentials).unwrap_or_else(|e| {
        eprintln!("ERROR (twitter): {}", e);
        eprintln!(
            "Create {} with client_id + client_secret, then run 'li_push --auth-twitter'.",
            cli.twitter_credentials
        );
        std::process::exit(1);
    });

    let token = twitter::load_token(&cli.twitter_token).unwrap_or_else(|e| {
        eprintln!("ERROR (twitter): {}. Run 'li_push --auth-twitter' first.", e);
        std::process::exit(1);
    });

    let token = twitter::refresh_token(&creds, &token, &cli.twitter_token).await;

    let yt_id = extract_youtube_id(video_input).unwrap_or_default();
    let enhanced_link = if !yt_id.is_empty() {
        format!("https://www.youtube.com/watch?v={}", yt_id)
    } else {
        video_input.to_string()
    };
    // X refuses native video longer than 2 minutes for non-premium accounts:
    // the chunked upload and processing both succeed, then POST /2/tweets 403s
    // with "This user is not allowed to post a video longer than 2 minutes".
    // So anything longer goes up as its first two minutes, with the caption
    // pointing at the full video. 118s rather than 120s because the limit is
    // "longer than 2 minutes" and ffmpeg cuts on frame boundaries — a file that
    // lands a few ms over would be rejected after the whole upload.
    let full_secs = probe_duration_secs(video_path);
    let trim_secs: Option<u32> = match full_secs {
        Some(d) if d > 120.0 => Some(118),
        _ => None,
    };
    if let (Some(d), Some(_)) = (full_secs, trim_secs) {
        eprintln!(
            "Video is {:.0}s — over X's 2-minute cap; posting the first 118s and linking the full video.",
            d
        );
    }

    // Which link the caption carries depends on whether we trimmed. Normally it
    // is the pre-enhancement original (the house convention, so every post
    // credits the source footage). But a trimmed post promises "full video", and
    // the full version of the excerpt people just watched is the Enhanced 4K
    // upload it was cut from — linking the pre-enhancement original there would
    // send them to a different, lower-quality edit than the one advertised.
    let post_link: &str = if trim_secs.is_some() {
        enhanced_link.as_str()
    } else {
        original_link.unwrap_or(enhanced_link.as_str())
    };

    // Caption: title + link. When trimmed, say so, so the excerpt is not
    // mistaken for the whole piece and the link reads as the way to finish it.
    let video_caption = if trim_secs.is_some() {
        build_tweet_caption(&format!("{}\n\nFirst 2 minutes — full video:", title), Some(post_link))
    } else {
        build_tweet_caption(title, Some(post_link))
    };

    // X rejects video above 1920x1200 (these are Enhanced 4K sources), and is
    // picky about codecs, so transcode to an X-friendly spec first: H.264 High /
    // yuv420p, longest edge <= 1280, even dimensions, 30 fps, AAC audio.
    let x_video_path = env::temp_dir().join(format!("li_push_x_video_{}.mp4", std::process::id()));
    eprintln!("Transcoding to an X-compatible video...");
    let mut tr_cmd = std::process::Command::new("ffmpeg");
    tr_cmd.args([
        "-y",
        "-i", video_path.to_str().unwrap_or_default(),
        "-vf", "scale='min(1280,iw)':'min(1280,ih)':force_original_aspect_ratio=decrease,scale=trunc(iw/2)*2:trunc(ih/2)*2",
        "-c:v", "libx264",
        "-profile:v", "high",
        "-pix_fmt", "yuv420p",
        "-r", "30",
        "-preset", "veryfast",
        "-crf", "23",
        "-c:a", "aac",
        "-b:a", "128k",
        "-movflags", "+faststart",
    ]);
    // Re-encoding anyway, so a plain output-side -t is exact and costs nothing.
    if let Some(t) = trim_secs {
        tr_cmd.args(["-t", &t.to_string()]);
    }
    tr_cmd.arg(x_video_path.to_str().unwrap_or_default());
    let tr = tr_cmd.output();
    let transcode_ok = matches!(&tr, Ok(o) if o.status.success()) && x_video_path.exists();
    // Without the transcode a long video is still long, and X only rejects it
    // at tweet creation — after the entire file has been uploaded. Skip the
    // native attempt in that case rather than spend the upload to be refused.
    let upload_path: Option<PathBuf> = if transcode_ok {
        Some(x_video_path.clone())
    } else if trim_secs.is_some() {
        eprintln!("WARNING: transcode failed and the video is over X's 2-minute cap — skipping the native attempt.");
        None
    } else {
        eprintln!("WARNING: transcode failed; uploading the original file.");
        Some(video_path.to_path_buf())
    };

    let video_result = match upload_path {
        Some(p) => {
            eprintln!("Posting to X / Twitter (native video)...");
            twitter::publish_video(&token.access_token, &p, &video_caption).await
        }
        None => Err("transcode failed for a video over the 2-minute cap".into()),
    };
    let _ = fs::remove_file(&x_video_path);
    match video_result {
        Ok(url) => {
            append_twitter_log(&yt_id, title, &url);
            eprintln!("Video published to X!");
            eprintln!("  Tweet: {}", url);
            eprintln!("  Link: {}", post_link);
            eprintln!("  Title: {}", title);
            return;
        }
        Err(e) => {
            eprintln!("WARNING: native video post failed: {}", e);
            eprintln!("Falling back to a frame image + link...");
        }
    }

    // Fallback: post a representative frame (1s in) + the video link.
    let frame_path = env::temp_dir().join(format!("li_push_x_frame_{}.jpg", std::process::id()));
    let ff = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-ss", "1",
            "-i", video_path.to_str().unwrap_or_default(),
            "-frames:v", "1",
            "-q:v", "2",
            frame_path.to_str().unwrap_or_default(),
        ])
        .output();
    let frame_ok = matches!(&ff, Ok(o) if o.status.success() && frame_path.exists());
    if !frame_ok {
        let _ = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-i", video_path.to_str().unwrap_or_default(),
                "-frames:v", "1",
                "-q:v", "2",
                frame_path.to_str().unwrap_or_default(),
            ])
            .output();
    }
    if !frame_path.exists() {
        eprintln!("ERROR: Could not extract a frame for the X image (is ffmpeg installed?).");
        std::process::exit(1);
    }

    // Image caption: title + link (original preferred), capped to 280 chars.
    let caption = build_tweet_caption(title, Some(post_link));

    match twitter::publish_image(&token.access_token, &frame_path, &caption).await {
        Ok(url) => {
            append_twitter_log(&yt_id, title, &url);
            eprintln!("Posted to X (frame + link)!");
            eprintln!("  Tweet: {}", url);
            eprintln!("  Link: {}", post_link);
            eprintln!("  Title: {}", title);
        }
        Err(e) => {
            let _ = fs::remove_file(&frame_path);
            eprintln!("ERROR: X post failed: {}", e);
            std::process::exit(1);
        }
    }
    let _ = fs::remove_file(&frame_path);
}

async fn auth_flow(cli: &Cli) {
    let creds = load_credentials(&cli.credentials).unwrap_or_else(|e| {
        eprintln!("ERROR: {}", e);
        eprintln!("Create {} with:", cli.credentials);
        eprintln!(r#"  {{"client_id": "...", "client_secret": "..."}}"#);
        std::process::exit(1);
    });

    // Step 1: Open browser for authorization
    let auth_url = format!(
        // r_member_postAnalytics (needed by --stats) is deliberately NOT requested
        // here: LinkedIn only grants it to approved applications, and asking for
        // an unauthorized scope makes the whole flow fail with
        // "unauthorized_scope_error" — which would break --auth for everyone.
        // Add it back once the app is approved for the analytics product.
        "https://www.linkedin.com/oauth/v2/authorization?response_type=code&client_id={}&redirect_uri={}&scope=openid%20profile%20w_member_social",
        creds.client_id,
        urlencoding::encode(REDIRECT_URI)
    );

    eprintln!("Opening browser for LinkedIn authorization...");
    eprintln!("URL: {}\n", auth_url);

    if let Err(e) = open::that(&auth_url) {
        eprintln!("WARNING: Could not open browser automatically: {}", e);
        eprintln!("Please open the URL above manually.");
    }

    // Step 2: Kill stale listeners on port 8092, then start local callback server
    if let Ok(output) = std::process::Command::new("lsof")
        .args(["-ti:8092"])
        .output()
    {
        if !output.stdout.is_empty() {
            let pids = String::from_utf8_lossy(&output.stdout);
            for pid in pids.trim().lines() {
                let _ = std::process::Command::new("kill")
                    .args(["-9", pid.trim()])
                    .output();
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }

    eprintln!("Waiting for callback on {}...", REDIRECT_URI);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8092")
        .await
        .expect("Cannot bind to port 8092");

    let (mut socket, _) = listener.accept().await.expect("accept connection");

    let mut buf = vec![0u8; 4096];
    let n = tokio::io::AsyncReadExt::read(&mut socket, &mut buf)
        .await
        .expect("read request");
    let request = String::from_utf8_lossy(&buf[..n]);

    // Extract code from GET /callback?code=XXX
    let query = request.split('?').nth(1).unwrap_or("");
    let query = query.split(' ').next().unwrap_or(query);
    let code: String = query
        .split('&')
        .find(|p| p.starts_with("code="))
        .and_then(|p| p.strip_prefix("code="))
        .unwrap_or("")
        .to_string();
    let code =
        urlencoding::decode(&code).unwrap_or(std::borrow::Cow::Borrowed(&code)).to_string();

    if code.is_empty() {
        eprintln!("ERROR: No authorization code received");
        eprintln!("Raw request: {}", request);
        std::process::exit(1);
    }

    // Send response to browser
    let response = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<h1>LinkedIn authorized! You can close this window.</h1>";
    tokio::io::AsyncWriteExt::write_all(&mut socket, response.as_bytes())
        .await
        .ok();

    eprintln!("Authorization code received. Exchanging for token...");

    // Step 3: Exchange code for token
    let client = reqwest::Client::new();
    let token_resp = client
        .post("https://www.linkedin.com/oauth/v2/accessToken")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&client_secret={}",
            urlencoding::encode(&code),
            urlencoding::encode(REDIRECT_URI),
            urlencoding::encode(&creds.client_id),
            urlencoding::encode(&creds.client_secret)
        ))
        .send()
        .await
        .expect("token exchange request failed");

    let token_status = token_resp.status();
    let token_text = token_resp.text().await.expect("read token response");

    if !token_status.is_success() {
        eprintln!(
            "ERROR: Token exchange failed ({}): {}",
            token_status, token_text
        );
        std::process::exit(1);
    }

    let token_data: serde_json::Value =
        serde_json::from_str(&token_text).unwrap_or_else(|e| {
            eprintln!(
                "ERROR: Failed to parse token response: {}\n{}",
                e, token_text
            );
            std::process::exit(1);
        });

    if let Some(err) = token_data.get("error") {
        eprintln!("ERROR: Token exchange failed: {}", err);
        eprintln!("Description: {}", token_data.get("error_description").unwrap_or(&serde_json::Value::Null));
        std::process::exit(1);
    }

    let access_token = token_data["access_token"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let refresh_token_str = token_data["refresh_token"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let expires_in = token_data["expires_in"].as_u64().unwrap_or(0);

    if access_token.is_empty() {
        eprintln!("ERROR: No access_token in response: {}", token_text);
        std::process::exit(1);
    }

    // Extract person_id from id_token JWT (returned with openid scope)
    let mut jwt_person_id = String::new();
    if let Some(id_token) = token_data["id_token"].as_str() {
        // JWT format: header.payload.signature — decode payload
        let parts: Vec<&str> = id_token.split('.').collect();
        if parts.len() >= 2 {
            let payload = parts[1];
            // Add padding
            let padded = match payload.len() % 4 {
                2 => format!("{}==", payload),
                3 => format!("{}=", payload),
                _ => payload.to_string(),
            };
            if let Ok(decoded) = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(padded.trim_end_matches('='))
            {
                if let Ok(claims) = serde_json::from_slice::<serde_json::Value>(&decoded) {
                    if let Some(sub) = claims["sub"].as_str() {
                        jwt_person_id = sub.to_string();
                        eprintln!("Person ID from id_token: {}", jwt_person_id);
                    }
                }
            }
        }
    }
    eprintln!("DEBUG: token response keys: {:?}", token_data.as_object().map(|o| o.keys().collect::<Vec<_>>()));

    // Step 4: Get person ID — try multiple endpoints
    eprintln!("Fetching person ID...");

    // Use JWT person_id if available, otherwise try API endpoints
    let mut person_id = jwt_person_id;

    // Try /v2/userinfo
    if let Ok(resp) = client
        .get("https://api.linkedin.com/v2/userinfo")
        .header("Authorization", format!("Bearer {}", access_token))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(text) = resp.text().await {
                if let Ok(data) = serde_json::from_str::<serde_json::Value>(&text) {
                    if let Some(sub) = data["sub"].as_str() {
                        person_id = sub.to_string();
                    }
                }
            }
        }
    }

    // Try /v2/me if userinfo failed
    if person_id.is_empty() {
        if let Ok(resp) = client
            .get("https://api.linkedin.com/v2/me")
            .header("Authorization", format!("Bearer {}", access_token))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(text) = resp.text().await {
                    if let Ok(data) = serde_json::from_str::<serde_json::Value>(&text) {
                        if let Some(id) = data["id"].as_str() {
                            person_id = id.to_string();
                        }
                    }
                }
            }
        }
    }

    // If still empty, ask user to provide it
    if person_id.is_empty() {
        eprintln!("WARNING: Could not fetch person ID automatically.");
        eprintln!("Please find your LinkedIn person ID and enter it.");
        eprintln!("You can find it at: https://www.linkedin.com/me/ (the URL will show your ID)");
        eprintln!("Or try: curl -H 'Authorization: Bearer {}' https://api.linkedin.com/v2/me", access_token);
        // Use a placeholder — user can update linkedin_token.json manually
        person_id = "UNKNOWN".to_string();
    }


    let token = Token {
        access_token,
        refresh_token: refresh_token_str,
        person_id: person_id.clone(),
        expires_in,
    };

    save_token(&cli.token, &token);
    eprintln!("Token saved to {}", cli.token);
    eprintln!("Person ID: {}", person_id);
    eprintln!("Expires in: {} seconds", expires_in);
    eprintln!("Ready to upload videos!");
}

async fn refresh_token(creds: &Credentials, token: &Token, token_path: &str) -> Token {
    if token.refresh_token.is_empty() {
        eprintln!("No refresh token available, using existing access token");
        return token.clone();
    }

    eprintln!("Refreshing access token...");
    let client = reqwest::Client::new();
    let resp = client
        .post("https://www.linkedin.com/oauth/v2/accessToken")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(format!(
            "grant_type=refresh_token&refresh_token={}&client_id={}&client_secret={}",
            token.refresh_token, creds.client_id, creds.client_secret
        ))
        .send()
        .await;

    if let Ok(resp) = resp {
        if let Ok(text) = resp.text().await {
            if let Ok(data) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(at) = data["access_token"].as_str() {
                    if !at.is_empty() {
                        let new_token = Token {
                            access_token: at.to_string(),
                            refresh_token: data["refresh_token"]
                                .as_str()
                                .unwrap_or(&token.refresh_token)
                                .to_string(),
                            person_id: token.person_id.clone(),
                            expires_in: data["expires_in"].as_u64().unwrap_or(0),
                        };
                        save_token(token_path, &new_token);
                        eprintln!("Token refreshed successfully");
                        return new_token;
                    }
                }
            }
        }
    }

    eprintln!("WARNING: Token refresh failed, using existing token");
    token.clone()
}
