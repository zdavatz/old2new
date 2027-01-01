# old2new

Improve video quality of old Da Vaz movies using [Real-ESRGAN](https://github.com/xinntao/Real-ESRGAN) AI upscaling.

## Requirements

- macOS (Apple Silicon) for local runs
- [yt-dlp](https://github.com/yt-dlp/yt-dlp) — `brew install yt-dlp`
- [ffmpeg](https://ffmpeg.org/) — `brew install ffmpeg`
- bc — `brew install bc` (usually pre-installed)

Real-ESRGAN is downloaded automatically on first run.

## Usage

### Local (macOS)

```bash
./enhance.sh "<youtube-url>"
./enhance.sh /path/to/video.mp4
```

**Important**: Always quote YouTube URLs to prevent the shell from interpreting `?` as a glob character. Local file paths don't need quoting (unless they contain spaces).

The script will:
1. Download the video via yt-dlp
2. Detect your machine specs (chip, GPU cores, RAM)
3. Benchmark one frame at 2x and 4x to estimate processing time
4. Check available disk space and warn if insufficient
5. Present enhancement options with time estimates:
   - **Option 1**: Minimal enhance (2x upscale)
   - **Option 2**: Maximum enhance (4x upscale)
6. Extract frames, upscale with Real-ESRGAN, and reassemble with original audio

### Google Cloud (one-command setup)

The `gcp_setup.sh` script handles everything: creates a GPU instance, installs deps, and starts enhancement.

```bash
# Setup and run
./gcp_setup.sh "<youtube-url>" [scale] [project-id] [zone]

# Check progress
./gcp_setup.sh status [project-id]
```

The script pre-checks video resolution and disk needs before creating the instance. If 4x upscale exceeds the 500GB GCP disk quota, it will suggest 2x instead.

#### Examples

```bash
# 4x upscale (default)
./gcp_setup.sh "https://www.youtube.com/watch?v=rX4ADnOa3G4"

# 2x upscale (for HD source videos or limited disk)
./gcp_setup.sh "https://www.youtube.com/watch?v=aefe1fn7Kf0" 2 old2new-davaz

# Check status with ETA
./gcp_setup.sh status old2new-davaz

# Download result when done
gcloud compute scp old2new-gpu:~/jobs/*/enhanced_*.mkv . --project=old2new-davaz --zone=us-central1-a

# DELETE instance when done to stop billing!
gcloud compute instances delete old2new-gpu --project=old2new-davaz --zone=us-central1-a
```

#### Prerequisites

1. Install gcloud CLI: `brew install --cask google-cloud-sdk`
2. Authenticate: `gcloud auth login`
3. Create a project with billing enabled
4. Request GPUS_ALL_REGIONS quota increase to 1

### Deploy (recommended — auto-selects GPU instance)

The `deploy.sh` script reads video metadata from `json/<video_id>.json`, determines the right GPU type, instance size, and deploys automatically:

```bash
# One-time setup
pipx install vastai
vastai set api-key YOUR_KEY

# Fetch video metadata first
./fetch_video_json.sh BR5U-miBmt4 c62HSWqoxKo

# Auto-deploy: finds running instance or proposes new one
./deploy.sh BR5U-miBmt4

# Deploy multiple videos (auto-selects multi-GPU if > 2 videos)
./deploy.sh c62HSWqoxKo 8wqZivWVLZs Ydkc8oZzHBY

# Update scripts + binaries on a running instance (auto-restarts via restart.sh)
./deploy.sh update 33326865

# Swap a single binary without disturbing other processes (safe during ffmpeg/upscaling)
./deploy.sh swap-binary 33326865 status_server    # upload + restart dashboard only
./deploy.sh swap-binary 33326865 gpu_scheduler    # upload + restart scheduler only

# Restart a process without uploading binaries (no disk risk, uses existing binary)
./deploy.sh restart 33326865 gpu_scheduler        # kills upscale.py children too
./deploy.sh restart 33326865 preparer
./deploy.sh restart 33326865 status_server
./deploy.sh restart 33326865 youtube_upload

# Soft update — upload all scripts/binaries as .new without restarting anything
./deploy.sh update-soft 33326865 33379097 33459088

# Destroy an instance
./deploy.sh destroy 33326865

# Analyze without deploying
./deploy.sh --plan c62HSWqoxKo BR5U-miBmt4
./deploy.sh --plan --vastai c62HSWqoxKo        # vast.ai only
./deploy.sh --plan --tensordock c62HSWqoxKo     # TensorDock only

# Search for a new instance (instead of reusing running ones)
./deploy.sh new c62HSWqoxKo 8wqZivWVLZs

# Add videos to an existing instance (validates GPU/CPU/RAM/disk fit)
./deploy.sh --instance 33283417 BR5U-miBmt4

# Prefer single or multi GPU
./deploy.sh --single BR5U-miBmt4
./deploy.sh --multi c62HSWqoxKo 8wqZivWVLZs
```

The script automatically:
- Determines GPU (RTX 4090 for SD ≤1.6 MP, RTX 5090 for HD)
- Calculates disk requirements per video
- Requires ≥3 GHz actual CPU for RTX 5090 HD (ideal 5+)
- **CPU verification**: vast.ai `cpu_ghz` is boost clock (not actual — e.g. Xeon 8481C listed 3.8 GHz, runs 2.7 GHz). Searches with `cpu_ghz>=4.0` boost to ensure ≥3.0 GHz actual. Instance listings show **CPU model name** (e.g. "Ryzen 9 9950X" vs "Xeon Platinum 8481C") so you can avoid slow server CPUs. Post-deploy CPU benchmark shows adjusted time estimates per video — final confirmation (Y/d) before deploying. Destroyed machines are blacklisted in `blacklist_machines.txt` and excluded from future searches (slow CPU, stuck loading, or Ctrl+C abort). Listings also show CPU release year, disk I/O speed (MB/s), and Docker image cache status (`Img: YES/-`).
- **Time estimates**: shows estimated hours per video based on resolution, scale, GPU type, and all pipeline phases (extraction, upscaling, reassembly, upload). GPU balance warning when longest video >2x shortest on multi-GPU. CPU-adjusted estimates after benchmark.
- Requires ≥32 vCPUs for RTX 5090 (cv2.imread/imwrite bottleneck on large PNGs), ≥16 for RTX 4090
- Validates existing instances before adding videos
- Warns if mixed GPU types (recommends separate deploys)
- Shows numbered list of matching instances — user chooses (not auto-cheapest)
- Deploys scripts, Rust binaries, credentials, and JSON queue
- Starts via `restart.sh` → 3-process architecture (preparer + gpu_scheduler + youtube_upload --watch + status_server)
- **Auto-destroy**: `restart.sh` also starts `self_destroy.sh` (when `/root/.vast_api_key` exists, which `deploy.sh` writes). It destroys the instance via the vast.ai API (`DELETE /api/v0/instances/<id>/`) once a job has been uploaded (`deleted job directory` in `upload.log`), `~/json` and `~/jobs` are empty and no ffmpeg runs, confirmed again 10 minutes later. Log: `/root/self_destroy.log`. To keep an instance after its queue finishes, `kill $(cat /root/self_destroy.pid)`.
- **Safety**: Ctrl+C auto-destroys created instance (no cost leak). Instance stuck loading > 10 min → asks to destroy. Dashboard HTTP proxy test after deploy — Enter key defaults to continue (not destroy). `swap-binary` and `restart` use PID files (`/root/<name>.pid`) for reliable process kill and restart. Each daemon writes its PID on start.

#### Dashboard (Rust)

Each instance runs a Rust dashboard binary (`status_server`) on port 8080, showing real-time progress for all pipeline phases. The binary is cross-compiled and deployed via `deploy.sh update`. `restart.sh` auto-detects glibc incompatibility and falls back to Docker image binaries (`/usr/local/bin/`) — works on both slim (glibc 2.39) and compat (glibc 2.35) images. Upload progress is shown via `youtube_upload` ProgressReader output parsed from `upload.log`.

| Phase | Progress shown |
|-------|---------------|
| downloading | yt-dlp download percentage |
| extracting | frames extracted / total estimated (from job_meta.json) |
| upscaling | frames done/total, fps per GPU |
| assembling | progress bar + ffmpeg frame count, speed (e.g. "frame 12345/44382 (28%) 30.5x") |
| uploading | upload percentage + file size (e.g. "45% of 1234 MB") |
| done | output file size |

Access via `http://<ssh-host>:<ssh-port+1>` on vast.ai. The dashboard auto-scans `~/jobs/` for live status and `~/json/` for the video queue — no manual `video_queue.json` needed. Each video has a compare view (`/compare/<id>`) showing original vs enhanced frames side by side — `upscale.py` keeps the last 10 input frames for this purpose.

**Deploying from a Mac — three traps hit on 2026-11-09** (re-enhancing `Hqa_G12v0Bw`, whose Enhanced 4K upload `wAin2xQtLKs` had come out at 7:35 of 28:52):

- **`grep -P` does not exist in macOS grep.** `deploy.sh new` parsed the instance id with it, got nothing, and reported `ERROR: Failed to create instance` — while vast.ai had in fact created the instance and was billing for it. The local parsers (instance id, `VAST_API_KEY` from `~/.zshrc`) now use `sed -E`; the two remaining `grep -oP` calls run on the Linux instance and are fine. After any such error, check `vastai show instances` before retrying, or you pay for two.
- **The compat image (`realesrgan-benchmark-compat`) does *not* contain the Rust workers.** `/usr/local/bin` holds only ffmpeg, ffprobe and deno, so `deploy.sh update` aborts on glibc 2.35 and `--instance` queues a JSON that no worker ever picks up. What worked: copy `enhance.sh` + `upscale.py` + `youtube_upload.py` and start the Bash pipeline directly (`nohup ./enhance.sh "<url>" 4 --job-name "<title>"`) — it needs only the image's Python/torch/ffmpeg/yt-dlp.
- **`youtube_upload.py` must not force its scope list onto the stored token.** Passing `SCOPES` to `Credentials.from_authorized_user_file` makes the refresh request scopes the token never had and fails with `RefreshError: invalid_scope` — after all the upscaling is done (2026-11-09). Fixed by loading the token with its own scopes; if an upload ever fails, the `_4x.mkv` stays in the job dir and `python3 youtube_upload.py --video-id=<original-id> "<mkv>"` retries it.
- **Re-enhanced 004 WORKS in PROGRESS** (2026-11-09, RTX 4090, 4x, ~7 h, ~$4): the old Enhanced 4K upload `wAin2xQtLKs` was truncated to 7:35 of 28:52; the CSV now points at the full `6PuT1n4QfcU`.
- **Why those uploads were truncated** (found 2026-12-08, when 070c KMARA came out at 7:28 of 29:17 and 045a SIBERIA had a 9:44 partial beside its full upload): neither `preparer` nor `enhance.sh` checked the download against YouTube's duration, and `preparer` ignored yt-dlp's exit status and renamed *any* leftover `.mp4`/`.mkv` — e.g. a partial per-format file after a byte-cap 403 — into place. The frames extracted from that fragment then set `total_frames`, so every later frame-count gate passed. Both now refuse a download (or extraction) below 95% of YouTube's duration and discard it.
- **Mac builds must not be deployed.** `target/release/` on a Mac holds arm64 Mach-O files, and `restart.sh`'s fallback to the Docker image's binaries only fires on `ldd … not found`, which a Mach-O file never prints. `deploy.sh` now uploads only x86-64 ELF builds, preferring `<crate>/target/x86_64-unknown-linux-gnu/release/`. Build them on the Mac with `cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.35` in `status_server_rs/` and `youtube_upload_rs/` (one-time: `brew install zig`, `rustup target add x86_64-unknown-linux-gnu`, `cargo install cargo-zigbuild`; `youtube_upload_rs` uses rustls so no OpenSSL is needed). And `pipx upgrade vastai` if the CLI answers `410 … /api/v0/instances/ is deprecated`.
- **The old auto-destroy in `gpu_scheduler` never fired** (removed 2026-12-28). Its idle check skipped while `pgrep -f 'youtube_upload|ffmpeg|preparer'` matched, and `youtube_upload --watch` and `preparer` run as permanent daemons. Even when it did fire, it sent `state: stopped`, and a stopped instance keeps billing its disk. Instances therefore sat idle after uploading (070c KMARA ~5 h) until `self_destroy.sh` replaced it.
- **`deploy.sh` reads vast.ai state from `--raw` JSON** (`actual_status`, `ssh_host`, `ssh_port`). vastai 1.x prints a boxed table, so the old `tail -1 | awk '{print $3}'` never saw `running`, and the wait loop offered to destroy a live instance (2026-12-28). The offer list's `$/hr` also leaves out disk: check `storage_cost` (one New Jersey host charged $1/GB/month, so $0.55/h became $1.24/h with 500 GB).
- **`ssh … restart.sh` used to hang** with every daemon running, because they inherited the SSH session's stdin. They now start with `< /dev/null`. Before starting anything by hand, check with `pgrep -a youtube_upload`: on 2026-12-28 a second `--watch` was started on the same job and had to be killed.
- **A slow first start ends `deploy.sh new`.** It waits 10 minutes for the instance, then asks *Destroy and blacklist machine?* and exits whatever the answer — on 2026-12-09 a host pulling the uncached image came up a few minutes later. Answer `n`, wait for `vastai show instances` to say `running`, then do Phase 8 by hand rather than using `--instance` (which only copies the JSON and expects workers that a fresh box doesn't have): copy `enhance.sh upscale.py multi_gpu_queue.sh restart.sh youtube_upload.py`, the Linux builds of the seven binaries, `client_secret.json` + `youtube_token.json`, `/root/.vast_api_key`, `json/<id>.json` into `/root/json/`, then `bash -c "cd /root && nohup ./restart.sh 1 > restart.log 2>&1 &"`.
- **Each machine's SSH key must be registered with vast.ai**, otherwise validation prints empty GPU/CPU/RAM/disk values and `Only GB free` (SSH answers `Permission denied (publickey)`). `vastai create ssh-key "$(cat ~/.ssh/id_ed25519.pub)"` for new instances, plus `vastai attach ssh <ID> "<key>"` for one already running.

### Legacy: Single Video (vast.ai)

The `vast_batch.sh` script also works for single videos:

```bash
./vast_batch.sh "https://www.youtube.com/watch?v=d6ph7n4k35Y"
./vast_batch.sh status
./vast_batch.sh download
./vast_batch.sh destroy
```

### Single Video / Batch (TensorDock)

Enhance videos on TensorDock GPU instances (SSH VMs with RTX 4090, auto-sized disk):

```bash
# One-time setup: export TENSORDOCK_API_KEY in ~/.bashrc

# Test with a single video (auto-calculates disk needs)
./tensordock_batch.sh test mgUOHubnEC8
./tensordock_batch.sh status          # shows dashboard URL, SSH command
./tensordock_batch.sh ssh 0           # SSH into instance
./tensordock_batch.sh download        # download when done
./tensordock_batch.sh destroy         # clean up

# Launch batch (multiple parallel instances)
./tensordock_batch.sh launch 4
./tensordock_batch.sh status

# List all 226 videos
./tensordock_batch.sh list
```

- **Auto disk sizing**: fetches exact resolution via `yt-dlp --dump-json`, calculates disk with 2.5x PNG compression + 20% safety margin
- **Auto GPU selection**: HD videos (>1.6 MP) auto-switch to RTX 5090 — refuses to launch on RTX 4090 where tiling would be 8x slower
- **Proven profiles**: SD-4x on 1x RTX 4090 Ottawa/Orlando (2.6-2.9 fps, $0.41-0.50/hr, 650-700GB) | SD-4x on 4x RTX 4090 British Columbia (~10.5 fps combined, $1.23/hr, 1646GB, ~70 min per 30-min video) | HD-2x on RTX 5090 Chubbuck (1700-3000GB, ~$0.75/hr)
- Queue multiple videos on one instance — fully automated pipeline per video:
  1. Upscale with Real-ESRGAN → 2. Upload to YouTube (copies title + "Enhanced 4K" suffix) → 3. Email juerg@davaz.com with old + new links → 4. Delete job dir to free disk
- OAuth credentials (`client_secret.json`, `youtube_token.json`) auto-deployed to instances via cloud-init write_files
- **Pip-based setup** (not Docker — slim image needs CUDA >=12.8 but many hosts have 12.7). Auto-detects GPU arch for correct PyTorch version (cu121 for Ada/Ampere, cu128 for Blackwell). Static ffmpeg downloads in parallel with pip install.
- Fast startup: disables Ubuntu unattended-upgrades via cloud-init bootcmd (~3-5min setup)
- Direct SSH access (user `user`, not root)
- Web dashboard on port 8080 via port forwarding

### Batch Processing (vast.ai — all 226 davaz.com videos)

The `vast_batch.sh` script also processes all 226 davaz.com videos in parallel on multiple RTX 4090 instances:

```bash
# Test with a single video first to check quality
./vast_batch.sh test
./vast_batch.sh status          # get dashboard URL
./vast_batch.sh download        # download when done
./vast_batch.sh destroy         # clean up test instance

# Launch full batch (4 parallel instances, ~15 days, ~$490)
./vast_batch.sh launch 4
./vast_batch.sh status          # monitor + open dashboard URLs in browser
./vast_batch.sh download        # download completed videos
./vast_batch.sh destroy         # clean up when done

# List all 226 videos
./vast_batch.sh list
```

- SD videos get 4x upscale, HD videos get 2x
- Job directories use movie titles (e.g., `~/jobs/CAMBODIA_DUST_of_LIFE/`)
- Greedy load-balancing distributes videos evenly across instances
- Each instance has a web dashboard with progress bars, log tail, and side-by-side frame comparison
- Dashboard accessible via `bore.pub` tunnel (vast.ai) or direct IP (GCP)

### Cloud GPU (manual setup via vast.ai / RunPod)

For processing individual videos, use `enhance_gpu.py` on a cloud GPU instance with CUDA + PyTorch:

```bash
# On a cloud instance with CUDA:
pip install realesrgan yt-dlp "numpy<2" "torchvision==0.15.2" "basicsr==1.4.2" opencv-python-headless
apt-get install -y ffmpeg
python3 enhance_gpu.py "<youtube-url>" [scale]
python3 enhance_gpu.py "<youtube-url>" [scale] --job-name "Movie_Title"
```

### Output

Enhanced videos are saved as `jobs/<video_id>/<video_id>_<scale>x.mkv` using libx264 with CRF 18 (visually lossless) and `-preset medium`. Auto brightness matching ensures the enhanced video has the same average brightness as the original (Real-ESRGAN can make videos too bright). We tested `-preset slow` vs `medium` — at CRF 18 the visual quality is identical (both are visually lossless). `slow` produces ~15% smaller files by searching harder for compression efficiency, but YouTube re-encodes all uploads anyway, making the smaller file size pointless. `medium` is ~2x faster for encoding, saving ~1h on 4K 50fps videos (e.g. 11566 frames at 3840x2160).

#### Brightness matching bug (fixed 2026-12-10)

Until 2026-12-10 `gpu_scheduler`'s brightness matching was wrong twice over:

1. **Wrong reference frames.** It compared 10 output frames with 10 frames from `frames_in/` — but in single-GPU mode `upscale.py` deletes every input frame except the last 10 (kept for the dashboard's compare view). So it measured the film's *closing* frames, usually a black fade, against output frames from across the whole film.
2. **Inverted direction.** ffmpeg's `eq=gamma=g` computes `out = in^(1/g)`, so `g > 1` brightens; the formula `ln(in)/ln(out)` had it backwards.

070c KMARA (re-enhanced 2026-12-09) shows both: closing frames at luma 16.5, output average 86 → gamma 2.5, clamped to 2.0 → the whole upload `Z6KPFqigav8` came out at 140 instead of 86. Repaired 2026-12-10 with `fix_brightness.sh Z6KPFqigav8 qSgiCb2aJa4 0.5` → `GKlLUg5KIwg` "(Enhanced 4K v1)", 1758 s, mean luma 85.6 vs the original's 85.6 (~1 h on a $0.16/h instance, 13 min of it the 4.3 GB upload); the CSV row points there; the too-bright `Z6KPFqigav8` was deleted the same day.
Now 20 output frames (first/last 5% skipped) are paired with **the same frame decoded from the source video** (`<id>.mkv`, frame N ↔ `(N-1)/fps`), `gamma = ln(out)/ln(src)`, clamped to 0.67–1.5; no source or fewer than 10 pairs → no correction.

Tools for the uploads made before the fix:

```bash
./check_brightness.py [--jobs 4] [--only ID,ID]   # → csv/brightness_check.csv
./fix_brightness.sh <enhanced-id> <original-id> <gamma>   # on a cloud CPU instance
```

`check_brightness.py` downloads original + Enhanced 4K of every row of `csv/davaz_enhanced_list.csv` at the lowest resolution, samples one frame every 10 s, and records the mean luma of both plus `fix_gamma` — the `eq=gamma=` that maps the Enhanced 4K back onto the original. Verdict `ok` = within 4 luma levels; `duration mismatch` = the row points at a different/truncated upload. Resumable; failed downloads are retried on the next run. Full run (2026-12-10, 244 rows, `csv/brightness_check.csv`): **191 ok**; among the videos of normal length only **4 slightly off** — 046b EGYENSULYBAN 102→111, Fundaziun Da Vaz – Ein Einblick 118→124, 039b Kazakh Television 95→90, Itzhak Frey gondolata a Felvidékről 106→98 — none visible without a side-by-side. KMARA (86→140) is the only serious case; the bug only bites hard when a film ends far darker or brighter than its average. The other flags are not the bug: **27 `duration mismatch`** — mostly shorts cut from a longer original (the CSV's `Original` is the long film, so the two can't be compared), plus rows pointing at a partial or different upload (070c's old `vHI2VvwFgSQ`, 088 Maidan 782 vs 486 s, 092 Tatra Tram 414 vs 187 s, BUDAPEST diary 2344 vs 2043 s, KAMCHATKA / BEAR and FISH 1753 vs 1547 s — worth a look as possible truncated uploads); **14 `error`** — age-restricted originals ("Sign in to confirm your age") and the uploads already marked unavailable. The 15–20 s shorts still flagged in the CSV (roadside BHUTAN, to TOO, WUNDERBLOCK, CHICKEN, Kamchatka, It's a Family Game, THE MESSAGE OF COLOR) carry the old 2-sample values: their re-measurement at ≥30 samples ran into YouTube's "Sign in to confirm you're not a bot" after ~600 downloads from one IP that day — rerun `./check_brightness.py --only <ids>` later (48 shorts did get re-measured; enter BHUTAN came out ok). Sampling is at least ~30 frames per video: at a flat 1 frame/10 s the 15 s short *enter BHUTAN* got 2 samples and was flagged 77→47, though both versions are identical (68.3 vs 68.2 when re-measured).

`fix_brightness.sh` needs no GPU: it downloads the Enhanced 4K's best rendition (YouTube serves 2160p VP9, ~2 GB for 30 min), checks it is complete, re-encodes every frame with the inverse gamma (libx264 CRF 18) and uploads it as `<original title> (Enhanced 4K v1)` with the original's description and tags. On a Ryzen 9 9950X (vast.ai, $0.16/h) a 30-minute film re-encodes at ~45–60 fps, i.e. ~15 min. It does **not** destroy the instance afterwards.

For example:

```
jobs/JXir0H9XPzY/
  JXir0H9XPzY.mkv            # original downloaded video
  JXir0H9XPzY_4x.mkv         # enhanced output
  frames_in/                  # original extracted frames
  frames_out/                 # upscaled frames
```

Job directories use YouTube video IDs (not titles — titles contain slashes, emojis, special chars that break paths). The dashboard reads the display title from `json/<video_id>.json` (lookup chain: `job_meta.json` → `json/{id}.json` → directory name).

The process is resumable — if interrupted, re-run the same command and it will skip already-completed steps (download, frame extraction, upscaled frames). Before reassembly, a **frame gap check** detects missing frames (caused by `deploy.sh update` or `rebalance` killing processes mid-frame) and re-upscales them to prevent black flicker in the output video.

#### Manual Cleanup

After a manual upload (e.g. when the upload step was skipped), clean up the job directory and move the JSON to `json_done/`:

```bash
./enhance.sh done json/8SvgnUHDdTU.json
```

This reads the `video_id` from the JSON file, deletes `~/jobs/<video_id>/` (freeing disk), and moves the JSON to `json_done/`.

#### Pre-flight Check

`enhance_gpu.py` runs a comprehensive pre-flight check before any processing:

- **GPU**: CUDA compute capability, VRAM, driver version, Blackwell (sm_120) detection
- **PyTorch**: Version, CUDA version, FP16 kernel compatibility test
- **CPU**: Model, clock speed, single-core benchmark (warns if too slow)
- **RAM**: Total and available memory
- **Disk**: Space available, read/write speed benchmark
- **PCIe**: Generation and lane width (bandwidth estimate)
- **Software**: ffmpeg (need 5+), numpy (need <2), opencv, basicsr, realesrgan, yt-dlp

If any check fails, it exits with specific fix commands — no wasted time downloading on broken instances.

**glibc compatibility check**: `deploy.sh` verifies the remote glibc version before uploading Rust binaries — both during initial deploy and `update`. Slim image binaries need glibc >=2.39, compat binaries need >=2.35. If the remote glibc is too old, deploy aborts early instead of uploading binaries that fail with "GLIBC not found". When glibc is 2.35-2.38, it checks for pre-built compat binaries in the Docker image (`/usr/local/bin/`) and `restart.sh` falls back to those automatically.

After the pre-flight check, a **pre-download disk estimate** fetches video metadata via `yt-dlp --dump-json` (without downloading) to calculate disk needs based on resolution, duration, and scale. If disk space is insufficient, it aborts before downloading — preventing wasted bandwidth and time on undersized instances.

#### Performance Tips

- **CPU cores matter for upscaling**: 4 vCPUs = 2.6 fps, 16 vCPUs = 7.0 fps on the same RTX 4090. The I/O pipeline needs 8 read + 8 write threads to keep the GPU fed. Always request 16+ vCPUs.
- **Disk speed matters**: 624 MB/s = 2.6 fps, 1207 MB/s NVMe = 7.0 fps. Need >=1000 MB/s NVMe for full GPU utilization.
- **CPU clock speed matters**: A Xeon Phi (272 cores @ 1.4GHz) was 4x slower than an EPYC (32 cores @ 2.25GHz) with the same RTX 5090, because `cv2.imread`/`cv2.imwrite` bottleneck on per-core speed. Prefer machines with >2GHz per-core.
- **RTX 5090 HD CPU benchmark** (1920x1200, 2x, tile=512):

  | CPU | GHz | fps | GPU Power | Notes |
  |-----|-----|-----|-----------|-------|
  | Xeon Gold 6530 | 0.9 | ~0.1 | ~60W | GPU idle, useless |
  | Xeon Platinum 8481C | 2.0 | 0.3-0.4 | ~400W | Minimum viable |
  | AMD Ryzen 9 7950X | 5.9 | **0.5** | 340W | Good |
  | AMD Threadripper PRO 7975WX | 8.2 | **0.5** | 384W | No gain over 5 GHz |
  | **AMD Ryzen 9 9950X** | 5.7 | **0.5** | 575W | **Best — low memory latency (2 CCDs)** |
  | AMD Threadripper PRO 9975WX | 5.3 | **0.5** | 450W | Slower than 9950X (4 CCDs, higher Infinity Fabric latency) |

  Core count doesn't matter for Real-ESRGAN (16 cores sufficient). **Memory latency** is the key differentiator: Ryzen 9950X (2 CCDs, compact) beats Threadripper PRO 9975WX (4 CCDs, more inter-chiplet hops) despite fewer cores.

  Above ~5 GHz, the bottleneck shifts from CPU to disk I/O — no further fps gain. **Minimum 3 GHz for RTX 5090 HD, ideal 5+ GHz.** Below 2 GHz the GPU is essentially idle.
- **RTX 5090** (Blackwell): Needs PyTorch 2.6+ with CUDA 12.8. PyTorch 2.10 tested — no speedup over 2.7 for Real-ESRGAN.
- **Pre-built Docker images** — **always use the slim image** for new setups on vast.ai, TensorDock, RunPod, Packet.ai. No pip install, no patching needed = 5-8 min faster per instance:
  - `ghcr.io/zdavatz/realesrgan-benchmark:latest` — **slim ~4.5GB (default, driver ≥570)**
  - `ghcr.io/zdavatz/realesrgan-benchmark-compat:latest` — **compat ~4.5GB (CUDA 12.1, driver ≥530)** — auto-selected by `deploy.sh` when host driver <570. ~~Includes pre-built Rust binaries~~ — it does **not** (checked 2026-11-09: `/usr/local/bin` has only ffmpeg/ffprobe/deno); see the Mac deploy notes below.
  - `ghcr.io/zdavatz/realesrgan-benchmark-full:latest` — full ~8GB (+ TensorRT, ONNX Runtime, for benchmarks only)
  - Built from `nvidia/cuda:12.8.0-runtime-ubuntu24.04` (important: `runtime` not `base` — base lacks CUDA libs)
- **yt-dlp JS challenge**: Since ~March 2026, YouTube requires JS challenge solving. yt-dlp needs `--remote-components ejs:github` and `deno` installed, otherwise it falsely reports "This video is not available". The slim Docker image includes deno. `enhance_gpu.py` adds this flag automatically.
- Frame extraction uses parallel ffmpeg workers (up to 16) on multi-core machines.
- Upscaling uses a parallel I/O pipeline (threaded pre-read + async write) to overlap CPU and GPU work.
- VRAM-based auto-tiling prevents OOM errors on different GPU sizes.

## GPU Selection Guide

Two GPU profiles handle the entire davaz.com video collection:

| Profile | GPU | VRAM | Use Case | Speed | Cost/hr | Tiling |
|---------|-----|------|----------|-------|---------|--------|
| **SD-4x** | RTX 4090 | 24GB | SD videos ≤1.6 MP (e.g. 640x480) | 7.0 fps | ~$0.50 | None |
| **HD-2x (low-res)** | RTX 5090 | 32GB | HD videos ≤1.6 MP (e.g. 960x720) | 1.7 fps | ~$0.69 | None |
| **HD-2x (high-res)** | RTX 5090 | 32GB | HD videos >1.6 MP (e.g. 1920x1200) | 0.5 fps | ~$0.69 | tile=512 |

The RTX 4090 handles all SD videos without tiling. The RTX 5090 handles HD videos — low-res HD without tiling (1.7 fps), high-res HD with tiling (0.5 fps). Tiling is auto-detected per video based on resolution vs VRAM.

### RTX 4090 vs RTX 5090 for Real-ESRGAN

| Aspect | RTX 4090 (24GB) | RTX 5090 (32GB) |
|--------|-----------------|-----------------|
| SD 4x (640x480) | **7.0 fps** (16 vCPUs) | ~2+ fps |
| HD 2x (960x720) | tiling (slow) | **1.7 fps** (no tile) |
| HD 2x (1920x1200) | 0.3 fps (tiling) | **0.5 fps** (tile=512) |
| Cost/hr | ~$0.50 | ~$0.69 |
| Best for | SD videos ≤1.6 MP | HD videos (any resolution) |

**Datacenter GPUs are NOT suitable for Real-ESRGAN** (except GH200) — tested:
- **GH200 Grace Hopper 96GB: 0.74 fps** — FASTEST GPU tested! ARM Grace CPU + NVLink eliminates CPU↔GPU bottleneck. But $2.26/hr and ARM64 (no x86 Docker images)
- RTX Pro 6000 S Server 96GB (600W): 0.62 fps — 5x more expensive per frame than RTX 5090
- B200 179GB: 0.57 fps — same speed as RTX 5090 but 4x more expensive. Only draws 205W of 1000W TDP
- H100 PCIe 80GB (350W): 0.46 fps — only 147W/350W utilized, $1.90/hr
- RTX Pro 6000 WS Max-Q 96GB (300W): 0.44 fps — power-throttled
- L40S 48GB (350W): 0.3 fps — slower than RTX 5090 despite more VRAM
- A100 80GB (300W): 0.07 fps — far too slow

**Rule of thumb**: Use RTX 4090 for SD (≤1.6 MP). Use RTX 5090 for HD. The RTX 5090 ($0.69/hr) is the most cost-effective GPU for Real-ESRGAN — no datacenter GPU comes close on price/performance.

### Multi-GPU Scaling

Multi-GPU scales **linearly** — each GPU runs its own process on a different video:

| GPUs | Resolution | Combined fps | Speedup | $/hr (vast.ai) |
|------|-----------|-------------|---------|----------------|
| 1x RTX 4090 | SD 646x480 4x | 2.9 fps | 1.0x | $0.50 |
| 4x RTX 4090 | SD 646x480 4x | **~10.5 fps** | **3.6x** | $1.23 |
| 1x RTX 5090 | HD 1920x1200 2x | 0.36 fps | 1.0x | $0.38 |
| 2x RTX 5090 | HD 1920x1200 2x | 0.73 fps | 2.0x | $0.80 |
| 4x RTX 5090 | HD 1920x1200 2x | 1.47 fps | **4.1x** | $1.50 |

No code changes needed in `enhance_gpu.py` — just run multiple instances with `CUDA_VISIBLE_DEVICES`. The dashboard supports multi-GPU (per-GPU fps, temperature, utilization).

**Multi-GPU segment splitting for single videos:** Use `./deploy.sh --multi-one [N] <video_id>` to split one long video across 4 or 8 GPUs. Each GPU processes its own frame range (`--start/--end`), avoiding disk I/O contention. Linear speedup — 8 GPUs = ~8x faster. Example: BLUEPRINTS of LIFE on 8x RTX 5090 = ~8h/$39 vs 1x RTX 5090 = ~50h/$59 (faster AND cheaper). `multi_gpu_queue.sh` auto-detects when only 1 video is in the queue and triggers segment splitting. Free GPUs also dynamically join remaining videos (take tail segments).

**Smart segment splitting (tested):** The gpu_scheduler counts actual missing frames (not in frames_out) and distributes WORK evenly across GPUs. Example: 201 frames_in, 150 already done, 51 missing → GPU 0 gets 26 frames, GPU 1 gets 25 frames. Old 50/50 index split would give GPU 0 zero work (its half already done) while GPU 1 does everything.

**Rebalance:** `./deploy.sh rebalance <instance_id>` redistributes remaining frames across all GPUs at any time. Useful when some GPUs finished early and others still have hours left.

**Disk sizing for multi-GPU:** With 4 GPUs parallel, each GPU needs its own disk budget (total / 4). At 1920x1200 2x with 500GB: max ~5min per video. For short HD videos (<5min), 4x RTX 5090 at $1.35/hr on vast.ai Sichuan is ideal — processes 30 short videos in ~20min.

**3-Process Architecture — JSON is the contract:**

`deploy.sh` uploads `<yt-id>.json` to `~/json/`, triggering an automatic pipeline:

| Process | Polls | Reads from JSON | Writes to JSON | Output |
|---------|-------|-----------------|----------------|--------|
| **preparer** | `~/json/*.json` | video_id, scale | `total_frames` | `~/jobs/<yt-id>/frames_in/` |
| **gpu_scheduler** | `~/jobs/<yt-id>/frames_in/` | `total_frames` | `confirmed_frames_out`, `output_mkv` | `~/jobs/<yt-id>/<yt-id>_2x.mkv` |
| **youtube_upload --watch** | `~/jobs/<yt-id>/` | `confirmed_frames_out` | `.uploaded` lock | YouTube upload + email |

No process starts before the previous has confirmed via JSON. One JSON in → one YouTube video out.

- **preparer** (Rust) — Downloads via yt-dlp, extracts frames via ffmpeg. No GPU needed.
- **gpu_scheduler** (Rust) — Distributes GPUs proportionally, runs `upscale.py` with smart segment splitting (by actual missing frames), reassembles with ffmpeg + brightness matching. Frame count verification gate prevents corrupt videos.
- **youtube_upload --watch** (Rust) — Uploads to YouTube, sends email to juerg@davaz.com, writes `.uploaded` lock. Also works in single mode: `youtube_upload <file> --video-id=<id>`.

### Create YouTube Short From Existing Video

```bash
# Extract 12:44-13:14, upload as "poco forte" with description "Eugen Beck" (public)
cd /Users/zdavatz/software/old2new
./create_short_rs/target/release/create_short \
  iXs-sL-Sf8w -s 12:44 -e 13:14 \
  -t "poco forte" -d "Eugen Beck"

# From full URL, unlisted, keep local file after upload
./create_short_rs/target/release/create_short \
  "https://www.youtube.com/watch?v=iXs-sL-Sf8w" \
  -s 8:37 -e 8:57 -t "back ache" -d "Eugen Beck" \
  --privacy unlisted --keep

# Download only (skip upload), force a specific yt-dlp format
./create_short_rs/target/release/create_short \
  iXs-sL-Sf8w -s 23:20 -e 23:42 -t "challenge" -d "Eugen Beck" \
  -f "271+140" --dry-run
```

Rust binary (`create_short`) for extracting a time segment from any YouTube video and re-uploading it as a new YouTube video with a custom title and description. Pipeline: yt-dlp `--download-sections "*START-END" --force-keyframes-at-cuts` (default format `bestvideo[height<=2160]+bestaudio/best`, mp4 output) → upload via Google YouTube API (resumable, with progress). Reuses auth from `youtube_upload_rs` — same `client_secret.json` + `youtube_token.json` (Python google-auth format). Required: `--start`, `--end`, `--title`, `--description`. Optional: `--privacy {public|unlisted|private}` (default public), `--format` (yt-dlp selector), `--output`, `--keep` (don't delete after upload), `--dry-run`. Default output `/tmp/create_short/<sanitized-title>_<start>-<end>.mp4`. Description on the new video is auto-suffixed with `\n\nOriginal: <url> (<start>-<end>)` linking back to the source video. Run from the project dir so credential files are auto-discovered.

### Create Shorts GUI (desktop app)

Cross-platform eframe/egui desktop app wrapping the same pipeline as `create_short` for non-CLI users — built so Jürg can self-serve.

- **Settings** (click the app icon, top-right) takes a Google OAuth Desktop client_id + client_secret. Each user brings their own Google Cloud project + quota; nothing is embedded in the binary.
- **One-time browser sign-in** mints a refresh token cached at `~/Library/Application Support/create_shorts/token.json` (or platform equivalent).
- **Preview button** downloads the segment via yt-dlp and opens it in your default video player without uploading.
- **Title overlay** (1.0.24+): a checkbox + color picker burns the title into the frame for 3 seconds (starting 1 s in). Since **1.0.33** a **Title position** picker — a small 16:9 box with a draggable "Title" handle — lets you place the title anywhere in the frame (drag left/right for horizontal, up/down for vertical; defaults to bottom-left), with a live x%/y% readout and a Reset button. Rendered in pure Rust and composited with ffmpeg's `overlay` filter so it works on Homebrew's stock ffmpeg (no `drawtext`/libfreetype needed). Applies to both Preview and Upload.
- **Fade-out** (1.0.26+): a checkbox (default **on**) that holds the last image for the chosen number of seconds and fades that held frame to black, making the short that many seconds longer — while the **sound keeps playing underneath** (the real audio that follows the cut in the source video) and fades out together with the picture. Since **1.0.27** an adjacent field sets the duration in seconds (1–60, default 10). The faded variant (and the small continuing-audio clip) is cached so Preview → Upload doesn't re-fetch or re-encode. Applies to both Preview and Upload. *(History: up to 1.0.30 the held frame fell silent; 1.0.31 kept the sound but dropped the held frame; **1.0.32** does both — held frame **and** continuing sound.)*
- **Fade-in** (1.0.28+): a checkbox (default **off**) with its own duration field (1–60 s, default 10) that freezes the first frame at the start for that many seconds. Since **1.0.71** two radios pick what the held frame does — **from black →** (the original behaviour: picture and sound fade in from black/silence, then the movie plays from that frame) or **hold bright →** (the very first image simply stands at full brightness for the chosen seconds, then the movie begins; the sound stays silent under the held frame and starts with the movie). Symmetric to Fade-out; the two can be combined (fade-in opens, fade-out closes). Applies to both Preview and Upload.
- **Stretch** (1.0.29+): a checkbox (default **off**) with a duration field (1–120 s, default 5) that slows the selected clip down so it lasts that many seconds longer. Picture and sound stay in sync (no frames added or dropped — the existing frames just play slower). Fade-in and fade-out durations are unaffected; only the movie content is stretched. Applies to both Preview and Upload.
- **Cookie auto-detect**: the Settings dialog probes for installed browsers (chrome/brave/chromium/edge/firefox/opera/safari/vivaldi) and labels detected ones in the dropdown. A **Test** button verifies the chosen browser actually grants yt-dlp cookie access, useful for age-restricted videos.
- **Segment cache** at `~/Library/Caches/create_shorts/segments/` reuses identical (video, start, end) re-requests so Preview → Upload doesn't re-download.
- **Dependency check**: probes `yt-dlp` / `ffmpeg` / `ffprobe` at startup. On macOS, an "Install with Homebrew" button shells out `brew install …` for whatever is missing (ffmpeg covers ffprobe). If Homebrew isn't installed, the banner shows the standard `/bin/bash -c "$(curl …)"` install command. Linux/Windows fall back to apt/scoop hints.
- **In-app update check** on startup, plus a "Check for updates" button in Settings. New versions show a blue banner. On macOS (1.0.10+), if the running binary is inside an `.app` bundle, the banner offers an **Update now** button: it downloads the notarized DMG with a live progress bar, verifies the new bundle's signature, stages it next to the current install, and a tiny detached helper script swaps the bundles + relaunches once the app exits — Sparkle-style, so dyld can't see a replaced executable. Linux/Windows still link out to the GitHub release page.
- **Send via WhatsApp** (1.0.11+): after a successful upload, the success banner shows a **Send via WA** button that pushes the YouTube link (with title) to a configured WhatsApp recipient. Self-contained — Settings has a **Setup WhatsApp** button that materialises bundled `send-text.mjs` / `login.mjs` / `list-recipients.mjs` + `package.json` into `<config_dir>/whatsapp/` and runs `npm install` (Baileys + qrcode-terminal + pino), and a **Link WhatsApp** button that runs the QR-code flow inside a modal so you can link the device with WhatsApp on your phone (Settings → Linked Devices → Link a Device). 1.0.14 ports the link flow from `~/software/pegelstand/whatsapp/login.mjs` (success on first `connection: open`, reconnect once on status 515, wipe + retry on 401/403). 1.0.15 fixes a creds-persistence race that was leaving `auth/creds.json` at 0 bytes after every "successful" link (chained `lastSavePromise` + final explicit `saveCreds()` + size-poll up to 3 s before exit). No pegelstand dependency, no shared client. Recipient is a phone number (digits, e.g. `41791234567`) or a group JID (`...@g.us`). Requires Node.js + npm in `PATH`.
- **Recipient picker** (1.0.15+): Settings has a 📞 **Browse** button next to the WhatsApp recipient field. Spawns `list-recipients.mjs`, which calls `sock.groupFetchAllParticipating()` and shows the linked account's groups in a filterable modal — click a row to populate the recipient field. The list is cached at `<wa-dir>/recipients.json` so subsequent opens are instant while a background refresh runs. 1:1 contacts aren't enumerable from a saved-session connect (Baileys only pushes contacts during initial pair), so the success banner exposes a separate **Send to person…** button that opens `https://wa.me/?text=<title>%0A<url>` and lets WhatsApp's native UI handle contact selection — no recipient pre-config required.
- **Upload history** (1.0.18+): a 📜 **History** button in the upper-left of the top bar opens a modal listing every successful upload from this app — newest first, with timestamp, title, URL and start–end. Each title is a clickable link that opens the YouTube video in the system browser. A filter box narrows the list by title or URL. Persisted at `<config_dir>/uploads.jsonl` (one JSON object per line, append-only) so the history survives restarts and never gets corrupted by a partial write at the tail. Each row is written when the pipeline emits `Done` — so previews and failed uploads aren't logged.
- **Direct upload tab** (1.0.19+): an **⬆ Upload** button next to 📜 History opens a modal for uploading a local video file straight to YouTube — no yt-dlp, no segment extraction. Fields: file path (drag-and-drop a video into the window, or click **Choose file…** in 1.0.20+ to open the native file picker), title, description, privacy. Reuses the same OAuth + resumable upload code path as the create-shorts flow, streams progress into the modal's own log + progress bar, and records the result in the same `uploads.jsonl` history file.
- **Post to davaz.com** (1.0.16+): after a successful upload the green banner gets a **Post to davaz.com** button next to *Send via WA*. Click it and the GUI POSTs `{url, tag_color?}` to `https://davaz.com/api/videos` with `Authorization: Bearer <token>`; the server fetches the YouTube metadata, classifies the video by duration into CLI / SHO / MOV, inserts an `artobjects` row, and optionally appends the title as a promoted tag. On success the GUI logs `✅ Posted to davaz.com — id=N (MOV/SHO/CLI): <title>` so Jürg sees confirmation in the log pane and on the banner. Settings has one field: `davaz.com token:` (password-style, sourced from a single line in `etc/api_tokens` on the server). The tag color is **auto-detected from the description (1.0.17+)** — write `yellow` or `purple` anywhere in the form description text and that color is sent with the request; if neither word is present, no tag is added. Whichever word appears first wins. The button is disabled until the token is set; 409 (already exists) and 401 (bad token) errors surface verbatim in the banner.
- **Persisted across restarts**: log (`<config_dir>/log.txt`, last 5000 lines) + form fields (eframe storage), so closing mid-edit doesn't lose work.

```bash
cd create_shorts_gui
cargo build --release
./target/release/create_shorts_gui
```

Releases: push a tag `create-shorts-vX.Y.Z` from `main` and the workflow at `.github/workflows/create-shorts-release.yml` builds Linux + Windows binaries plus a notarized macOS universal DMG (Developer ID signed, hardened runtime, stapled via `notarytool`). Requires repo secrets: `MACOS_DEVELOPER_ID_CERTIFICATE`, `MACOS_DEVELOPER_ID_CERTIFICATE_PASSWORD`, `APPLE_API_KEY_P8`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`. Without those, the DMG ships unsigned.

### Upload Any Video File to YouTube

`yt_upload_file.py` uploads a local file with a title of your choice (no "(Enhanced 4K)" naming) — e.g. a master delivered via SwissTransfer. Run with the venv that has the Google libraries (`venv/bin/python`).

```bash
# One-time: authorize (prints a URL; sign in as juerg@davaz.com, pick the channel, e.g. @gozipa)
venv/bin/python yt_upload_file.py auth
# Browser on another machine? Paste its final http://localhost:8095/?... address into curl here:
curl "http://localhost:8095/?state=...&code=..."

# Upload (private by default), then publish once checked
venv/bin/python yt_upload_file.py upload master.mp4 --title "China Century 21 – 22 Essays (4K Master)"
venv/bin/python yt_upload_file.py public HOhFM9UuRtc
```

The token (`auth/youtube_upload_token_juerg.json`) carries the `youtube` scope as well as `youtube.upload`, since upload alone cannot change a video's privacy afterwards. The channel is whichever one is chosen in Google's account dialog; `auth` prints it.

**Downloading from SwissTransfer** (`https://www.swisstransfer.com/dl/<link>`): the page embeds the file list as JSON (`<script data-page="app">` → `props.transfer.files`). `https://www.swisstransfer.com/api/1/links/<link>/files/<file>` returns a signed download URL that is valid for one hour, so request a new one before resuming with `curl -C -`.

**Notify by mail with `gmail_send.py` only** (never the Gmail web/MCP compose path, which rewrites links to `google.com/url?q=…`). On a new machine copy `client_secret_gmail.json` (project `fundaziun-davaz`) over first, otherwise the script falls back to the internal-only `client_secret.json` and Google answers `403 org_internal`.

### TikTok Upload

```bash
# First time: authenticate with TikTok (opens browser for OAuth2 PKCE flow)
./tk_push_rs/target/release/tk_push --auth

# Upload video (direct post, requires approved app)
./tk_push_rs/target/release/tk_push video.mp4 --title "My Video" --privacy public

# Upload to inbox/draft (sandbox/unaudited apps)
./tk_push_rs/target/release/tk_push video.mp4 --title "My Video" --privacy self
```

Rust binary (`tk_push`) using TikTok Content Posting API. OAuth2 PKCE auth (S256 with hex-encoded SHA256 — TikTok deviates from RFC 7636 base64url). Local callback server on port 8091, auto-kills stale listeners. Chunked upload with progress (single chunk up to 64MB, 10MB chunks for larger files). Status polling until published. Sandbox apps must use `--privacy self` (inbox/draft endpoint). Credentials in `tiktok_credentials.json`, token in `tiktok_token.json`. Writes PID to `~/tk_push.pid`.

### LinkedIn Upload

**First-time setup**: register an app at https://www.linkedin.com/developers/apps with redirect URI `http://localhost:8092/callback` and request the products **Sign In with LinkedIn using OpenID Connect** + **Share on LinkedIn** (scopes `openid profile w_member_social`). Drop the Client ID + Primary Client Secret into `linkedin_credentials.json` (gitignored): `{"client_id": "...", "client_secret": "..."}`.

```bash
# First time: authenticate with LinkedIn (opens browser for OAuth2 + OpenID Connect)
./li_push_rs/target/release/li_push --auth

# Upload local video
./li_push_rs/target/release/li_push video.mp4 --title "My Video"

# Upload from YouTube URL (auto-downloads via yt-dlp, copies title + description)
./li_push_rs/target/release/li_push "https://www.youtube.com/watch?v=VIDEO_ID"

# Upload from YouTube video ID
./li_push_rs/target/release/li_push VIDEO_ID

# Lower quality if video exceeds 500MB LinkedIn limit
./li_push_rs/target/release/li_push VIDEO_ID --low-quality

# Random short Da Vaz Enhanced 4K video (from csv/davaz_enhanced_list.csv)
./li_push_rs/target/release/li_push --random-short

# List all previous uploads
./li_push_rs/target/release/li_push --list

# Friends only
./li_push_rs/target/release/li_push video.mp4 --title "My Video" --visibility CONNECTIONS
```

Rust binary (`li_push`) using LinkedIn Videos API + Posts API. OAuth2 auth with OpenID Connect (person ID from JWT id_token). Local callback on port 8092. 4-step upload: initialize → chunked upload (4MB parts with ETags) → finalize → create post. Supports YouTube URL/ID as input — auto-downloads via yt-dlp with title/description. Pre-checks duration (max 30 min) and filesize (max 500MB) — the size check passes the download format string to `--dump-json`, because without `-f` yt-dlp reports `filesize_approx` for its *own* default pick (`bestvideo+bestaudio` = the 2160p rendition on these Enhanced 4K uploads) rather than the ≤1080p VP9 one actually fetched, which made the gate reject videos that download fine (measured on `0m3zbyA2mvA`: 578.6 MB reported vs 90.0 MB real). `--low-quality` for 1080p fallback. Shows post URL after publish. Upload log in `logs/li_push_log.jsonl` prevents duplicate uploads. `--random-short` picks a random unuploaded short from `csv/davaz_enhanced_list.csv`, and once those run out falls back to the full-length videos in the same file (see "Long videos: post the first 30 minutes"). `--list` shows all previous uploads. Credentials in `linkedin_credentials.json`, token in `linkedin_token.json`. Writes PID to `~/li_push.pid`. Every post also links the **original** (pre-enhancement) video — sourced from the CSV `Original` column for `--random-short`, or parsed from the short's YouTube description (`Original: <url>`) for direct-URL inputs — appended to the LinkedIn commentary.

### Post logs travel with the repo

Which videos are already on LinkedIn and X is recorded in `logs/li_push_log.jsonl` and
`logs/li_push_twitter_log.jsonl`. Until 2026-10-01 these sat in `$HOME`, invisible to git, so a
clone on a second machine started from empty logs and would have re-posted everything.

They are now tracked, and `li_push` keeps them in sync on its own:

- before picking a video: `git pull --ff-only`
- after posting: `git add` + `git commit -- <the two log files>` + `git push`

The commit is limited to the two log files by pathspec, so unrelated work in the tree is never
swept in (the push does carry along any local commits already on the branch). Both steps are
best-effort — a failed pull or push prints a warning and the post still goes out — and
`--no-log-sync` disables them. Run outside a checkout, the logs fall back to `$HOME` as before.

To continue on another computer:

```bash
git clone https://github.com/zdavatz/old2new && cd old2new
(cd li_push_rs && cargo build --release)
# credentials and tokens are gitignored — copy them over or re-authorize:
#   linkedin_credentials.json  linkedin_token.json   (or: li_push --auth)
#   twitter_credentials.json   twitter_token.json    (or: li_push --auth-twitter)
./li_push_rs/target/release/li_push --random-short --twitter
```

Don't post from two machines at the same moment: the pull happens before the pick, so two
simultaneous runs can still choose the same video.

Three things a second machine got wrong on 2026-10-07, each silent until the post failed:

- **A stale binary.** `target/` is not in the repo, so an old build keeps whatever flags it
  was compiled with — the one found there predated `--twitter` altogether. Rebuild first.
- **No PO-token provider.** Without it the download 403s after ~10 MB (see "YouTube 403
  bot-detection" below); the provider is a per-machine install, not part of the checkout.
- **Expired tokens.** A LinkedIn token lasts 60 days and carries no refresh token, so one
  left over from an earlier session answers 401 and needs `li_push --auth` again.

Two ways a `--random-short` run can end without posting, both seen on 2026-10-08:

- **An age-restricted pick.** YouTube answers `Sign in to confirm your age` and the
  signed-out download is refused (`zkASrGEeX2Q`, "011a BUTIRSKAYA PRISON"). Nothing is
  posted and nothing is logged, so the video stays in the pool and a later run can draw it
  again — just rerun. To post it anyway, name it by ID with the browser's login and
  `--trim` (2026-10-19, `-rNd-pElc6s`, "fucking good KAMCHATKA", 33:38):

  ```bash
  li_push --twitter --trim --cookies-from-browser chrome -- -rNd-pElc6s
  ```

  The browser must be signed in to YouTube with an age-verified account. The per-session
  byte cap described below did *not* bite that time — 372 MiB came down in 30 s — so it is
  worth trying before assuming it will. `--` keeps an ID that starts with a dash from being
  read as a flag. `--trim` is needed because a video named on the command line otherwise
  aborts above 30 minutes; with it, it gets the same 29:50 cut and "full video" line as a
  `--random-short` pick. A video named by ID now also takes its `Original:` link from the
  CSV row, so the post credits the original exactly like a random one.
- **A dropped connection during the LinkedIn upload.** One `Broken pipe` on a single chunk
  (67 of 104) used to panic and discard the whole upload. Each chunk is an idempotent PUT to
  its own URL, so it is now resent up to four times with a growing pause before giving up.
- **A leftover temp file.** A run that dies after downloading — on 2026-10-19 a 466 MB file
  whose LinkedIn upload hit an expired token — left `li_push_yt_download.mp4` in the temp
  dir, and the next run's yt-dlp aborted with `No such file or directory: ….mp4.part` despite
  `--force-overwrites`. `li_push` now deletes every `li_push_yt_download.*` before it
  downloads.
- **A CSV row that points at the wrong upload.** On 2026-11-04 the 830 s "Pick and Pen"
  row carried `_j7GCIgrCIU`, which is a duplicate Enhanced 4K upload of the 15 s *short*,
  and that clip went to LinkedIn and X as if it were the film. (The 13:50 original,
  `d6ph7n4k35Y`, was never enhanced; the row's Enhanced column is now empty, which the
  picker skips.) `li_push` now aborts a `--random-short` pick before downloading when
  YouTube's duration is under half the CSV's — a merely stale value, like `gY_wU9Pj8ts`
  listed at 1291 s but served at 820 s, still passes — and discards any download whose
  probed length is more than 10% short of YouTube's duration or the trim target.
  When that guard fires, look for the row's title in `csv/davaz_enhanced_complete.csv`
  before marking anything: on 2026-12-08 "045a SIBERIA YOU ARE MY LIMIT" pointed at
  `TyEc6Q0eOt4`, a 584 s partial upload listed there as *nicht zugeordnet*, while the
  full 1775 s Enhanced 4K upload `U03DKEq8X3A` sat in the *zugeordnet* row — the fix was
  to repoint the row, not to mark it unavailable.
- **A video YouTube no longer serves.** "This video is unavailable" or "removed for
  violating YouTube's Terms of Service" fails on every draw. Such rows are marked
  `unavailable` in the CSV's optional sixth column, `Status`, and `--random-short` skips
  them; clear the cell to put a row back. Marked on 2026-12-02: `iXI4RQ7vrH4` (017 SIKKIM
  Stories), `d6fMr8xD374` (072a CHADOR CONDOM COFFEESHOP), `DqhK5Mm4Ido` (072b KOPFTUCH
  PARISER KAFFEEHAUS) and `1pUDVop1Cm8` (Base Camp Everest).
  **Update 2026-12-14:** no row is marked any more. All four had a second, full-length
  Enhanced 4K upload on the channel, as did 051a MISHA and KAMCHATKA – Two Poachers (empty
  Enhanced cell); the six rows now point there. Search the channel's uploads by title before
  marking a row or enhancing a video again. Only *Pick and Pen* (`d6ph7n4k35Y`) has no Enhanced
  4K; its original is already 2700x2160.

### Second LinkedIn round: `--repost`

By 2026-12-16 every available video was on LinkedIn, while ~20 shorts were still missing on X. `--repost` makes the picker and the duplicate check use the X log instead of the LinkedIn log, so

```bash
li_push --random-short --twitter --repost
```

posts a video that is not yet on X to both platforms, giving it a second LinkedIn post. Without `--repost` an exhausted LinkedIn pool exits 0 with `All N videos already uploaded to LinkedIn!` and posts nothing. In a posting loop, match that exact line. `All shorts already uploaded — falling back to full-length videos.` is not the end of the pool, and a looser `All .* already` pattern stops on it.

**Quote CSV titles that contain a comma.** `li_push` parses `csv/davaz_enhanced_list.csv` RFC 4180-style, so `"Iskola utca – magazin, MTV 03.12.1999"` must be in double quotes. Unquoted, every column shifts by one. On 2026-12-30 that post went out with `Original: MTV 03.12.1999` instead of a link and had to be patched (`PARTIAL_UPDATE`). Check new rows with Python's `csv` module: each row should have 5–6 fields and `Original` should start with `http`.


### Next round on both platforms: `--round N`

All 274 videos were on LinkedIn and X by 2026-12-31. `li_push --random-short --twitter --round 2` starts the next pass. A video is eligible until the X log (`logs/li_push_twitter_log.jsonl`) holds it N times, and each post adds one more entry. Picking works as in the first round: random, shorts first, then full-length videos (trimmed past 30 min on LinkedIn and 2 min on X). When the round is done, `All N videos already uploaded to LinkedIn!` appears, and `--round 3` continues. X did not reject the repeated captions as duplicates.
### Long videos: post the first 30 minutes

All 118 shorts in `csv/davaz_enhanced_list.csv` were on LinkedIn by 2026-08-31, so
`--random-short` had nothing left to pick and exited. It now falls back to the CSV's
full-length rows — 122 of them still unposted, 47 running past LinkedIn's 30-minute
ceiling.

An over-length pick is trimmed rather than skipped. `LINKEDIN_TRIM_SECS` is 1790, not
1800: the stream-copy cut lands on a packet boundary, which can be slightly past the
mark, and a file a few frames over 30:00 is refused at *post creation* — after the whole
upload has already gone up. The cut happens at download time via yt-dlp
`--download-sections "*0-1790"`, not afterwards, so the discarded footage never costs
anything against YouTube's per-IP byte allowance. The pre-download `filesize_approx`
gate is skipped for these, since the reported size is the whole video's; the
post-download size check still measures the real file.

**Do not add `--force-keyframes-at-cuts`.** It looks harmless but makes yt-dlp re-encode
the section itself — libx264 at CRF 23, preset medium — so the file arrives already H.264.
`ensure_h264` then used to return early on "already h264", and nothing enforced the 500 MB
budget: two trimmed posts died at the size gate (1109 MB on 2026-09-25, 663 MB on
2026-09-28). The first was misdiagnosed as a missing container duration; the libx264 log
line `crf=23.0` is what gave it away, since `ensure_h264` encodes at CRF 18 / veryfast.
Without the flag the section is a plain stream copy — exact at the start, since a cut at
0 always sits on a keyframe — and stays VP9, so `ensure_h264` does the one budgeted encode.
Verified on a 60 s section of the failing video: `vp9`, 60.0 s.

`ensure_h264` was hardened alongside, so the size guarantee no longer depends on which
codec happens to arrive:

- An H.264 input over 500 MB is re-encoded within budget instead of passed through.
- The pre-download size estimate no longer aborts (2026-10-23): it is printed as a note,
  because the conversion squeezes any sub-30-minute video under 500 MB and the check on the
  finished file is what decides. It had rejected a 29:13 video estimated at 721 MB.
- `probe_duration_secs` falls back to the video stream's duration when the container has
  none, so the bitrate ceiling is not silently dropped.
- The ceiling it applies is logged (`bitrate ceiling 3125 kbit/s over 1288s`), which makes
  the next failure diagnosable from the output alone.
- If the converted file is *still* over the limit, it is encoded once more against a hard
  `-b:v` target computed from the converted file's own duration — always readable, since
  ffmpeg just wrote that container.

The commentary then gains two lines:

```
<description>

First 29 minutes — full video: <Enhanced 4K link>

Original: <original link>
```

"Full video" points at the **Enhanced 4K upload, not the pre-enhancement original** —
someone who just watched half an hour wants the rest of *that* edit, and the original is
a different, lower-quality one. It is still credited on its own line. Eight of the
remaining rows carry an `Original` identical to their `Enhanced 4K` URL (no separate
original exists); the duplicate-link guard drops the redundant second line there.

Trimming applies only to `--random-short`. A video named explicitly on the command line
still aborts above 30 minutes — quietly posting a fraction of what was asked for would be
the wrong surprise.

The one exception is `--twitter-only` with an explicit video: nothing goes to LinkedIn, so
its ceiling does not apply, and X only ever gets the first two minutes anyway. There the
download is cut to `TWITTER_ONLY_FETCH_SECS` (130s — just past the 120s mark, so the probe
in `post_to_twitter` still labels the post as an excerpt) instead of aborting. This is how
a long video that `--random-short` already put on LinkedIn gets its X post afterwards:

```bash
./li_push_rs/target/release/li_push VIDEO_ID --twitter-only
```

### LinkedIn's commentary field is not plain text

The Posts API `commentary` field uses LinkedIn's "Little Text" format, which reserves
`\ | { } @ [ ] ( ) < > # * _ ~` as markup. An unescaped one of these does not error —
the API answers 201 (or 204 on a partial update) and the feed then renders only the text
*before* it. Nothing in the response reveals the loss.

Found 2026-09-15 on a document post whose 2997-character body showed up in the feed as the
two words ahead of its first `(`. The same bug had been silently truncating **every** video
post: the titles all carry `(Enhanced 4K)`, so the feed showed the title up to the
parenthesis and dropped the appended `Original:` link entirely.

`escape_commentary()` backslash-escapes the reserved set and is applied to the finished
commentary, link included. Anything else that POSTs to `/rest/posts` needs to do the same.

### YouTube 403 bot-detection & the PO-token provider

YouTube increasingly blocks unauthenticated / automated downloads. Three distinct defenses hit `li_push`, each with its own fix:

1. **Don't send cookies** — this is counter-intuitive, so it's first. Signing in makes things *worse*, on two independent counts: YouTube meters the HD byte allowance against the session (so the download 403s partway through), and yt-dlp ≥ 2026.08.19 skips the player clients that still serve HD when cookies are present (leaving only storyboards). Measured 2026-08-20 on the same video: signed-in stalled at ~9.6 MB on every one of a dozen attempts; signed-out pulled the full 13.98 MB VP9 stream first try. `li_push` therefore downloads signed-out by default. The flag is still there for videos that genuinely need auth (private / age-gated), accepting the cap as the price:
   ```bash
   ./li_push_rs/target/release/li_push VIDEO_ID --cookies-from-browser brave --twitter
   ```
   `--cookies-from-browser` accepts `chrome`, `brave`, `safari`, `firefox`, `edge`, … It's threaded into both the `--dump-json` metadata call and the download.

2. **Only 360p (or "images only") on offer** — the free clients (`web`/`tv`/`ios`) now require a **GVS PO token** (YouTube's SABR experiment) and otherwise serve nothing usable: `web` returns images-only, `tv` is SABR-only. The fix is the [bgutil PO-token provider](https://github.com/Brainicism/bgutil-ytdlp-pot-provider), which lets the **`mweb`** client present a PO token and be offered real HD. `li_push` auto-detects the provider (at its default path) and, when present, adds `--extractor-args "youtube:player_client=mweb"` to the download — so it "just works" where the provider is installed and falls back to yt-dlp defaults where it isn't (cloud instances, etc.).

3. **403 partway through the download** — since ~August 2026 YouTube enforces a **per-IP byte allowance per download** and 403s the instant it is exceeded. Measured on 2026-08-20: a fresh IP got ~19.5 MB per stream, which dropped to ~9.6 MB after a burst of rapid retries and recovers only with idle time. It is a hard wall, not a throttle — `--http-chunk-size`, `--limit-rate`, `--retries` and resuming all fail at the identical byte offset, and a Range request past the allowance is refused outright. yt-dlp upstream treats this as [an external issue](https://github.com/yt-dlp/yt-dlp/issues/17368), closed "not planned".

   The practical mitigation is to **ask for fewer bytes**, so `li_push` prefers the **VP9 (webm)** rendition over AVC: VP9 carries the same 1080p in roughly half the size (e.g. 18.5 MB vs 36.2 MB), which is often the difference between fitting under the allowance and not. Resolution is capped at 1080p because both platforms discard anything above it anyway (LinkedIn tops out there; X is downscaled to ≤1280 by `post_to_twitter`). Since LinkedIn expects H.264, a VP9 download is re-encoded locally (`ensure_h264`, CRF 18 — a codec swap, not a quality reduction).

   That re-encode has its own trap: **CRF 18 can make the file bigger than what was downloaded.** The VP9 source is already lossy — roughly 3 Mbps on a 1080p60 rendition — while libx264 chasing near-transparency happily spends triple that. Measured on `uoIxmJeb6Kg` (8:12, 1080p60): 188.7 MiB came down, 606 MB came out, and the 500 MB gate rejected a video whose *download* had passed the same gate comfortably — while suggesting `--low-quality`, which would have been the wrong fix for a file that was never too big. `ensure_h264` therefore derives a bitrate budget from the duration (95% of 500 MB, minus the AAC track at its real 128 kbit/s. It used to be a flat 20 MB reserve for audio and container, which stopped holding once trimmed posts reached 29:50: 128 kbit/s of audio alone is ~27 MB there, and `050c BORN to MOVE` came out at 506 MB on 2026-09-29 even after the hard `-b:v` retry. The 5% margin also absorbs that a single-pass encode never lands exactly on its target) and passes `-maxrate`/`-bufsize` next to the CRF. The ceiling only binds when CRF 18 would have overshot anyway, and it caps bitrate at unchanged resolution — it is not the `--low-quality` downgrade. The same video came out at 451.8 MB and posted. If ffprobe cannot report a duration no budget is computed, and the size gate downstream still catches an overshoot.

   If a download still 403s, the only remedy is to **stop and let the IP idle for a few hours** — retrying immediately shrinks the allowance further. To sidestep this class of failure entirely, export the masters once with `yt_export.py` (below) and post from local files.

### Exporting our own videos (`yt_export.py`)

Downloading our own uploads back out of YouTube via yt-dlp is a fight we don't need to have — the [Data Portability API](https://developers.google.com/data-portability) is the supported way for an account to export its own data. It has no bot detection, no PO-token requirement and no byte allowance, and it hands back the **original uploaded file** rather than a transcode. Note the YouTube *Data* API v3 cannot do this: it has no download endpoint, by design, even for videos you own.

```bash
./yt_export.py --auth        # one-time consent (sign in as the channel owner)
./yt_export.py               # initiate + poll + download into exports/
./yt_export.py --poll        # resume polling a job started earlier
./yt_export.py --reset       # release one-time access before the next export
```

Then post straight from disk, with no YouTube round-trip at all:

```bash
./li_push_rs/target/release/li_push exports/<video>.mp4 --title "…" --twitter
```

**One-time Cloud console setup:**
1. Enable the **Data Portability API** in the project.
2. Create an OAuth client of type **Desktop app**; save the JSON as `client_secret_dataportability.json` (gitignored).
3. On the consent screen, add the channel-owner account as a **test user** — the `dataportability.*` scopes are sensitive, so an unverified app only works for test users.

**Things worth knowing:**
- Availability is limited to ~30 countries (EEA, UK, **Switzerland**) — we're covered.
- The export is scoped to whichever account you sign in as, so use the one owning the channel (@gozipa for the Enhanced 4K shorts, @jdavatz for the originals).
- Archive jobs take *"several minutes, several hours, or even several days"* (max 7). The script polls and is resumable — Ctrl-C is safe, the job id is saved.
- The job must be initiated **within 24h** of authorization.
- Signed download URLs expire after **6 hours** (data stays available 14 days). If a download is refused, `--poll` again to mint fresh URLs.
- Default access is one-time: the granted scopes stay exhausted until `--reset` (Google resets automatically 14 days after the first initiate).
- It's bulk, not per-video — you get the account's uploads, not a single chosen id.

   **One-time provider setup** (macOS, needs Node.js + deno, both already used elsewhere here):
   ```bash
   # 1. yt-dlp plugin (into yt-dlp's plugin dir, survives brew upgrades)
   pip3 install -U --target ~/.config/yt-dlp/plugins/bgutil-pot bgutil-ytdlp-pot-provider

   # 2. provider backend at the plugin's DEFAULT server_home (no extractor-arg needed)
   git clone --single-branch --branch 1.3.1 \
     https://github.com/Brainicism/bgutil-ytdlp-pot-provider.git ~/bgutil-ytdlp-pot-provider
   cd ~/bgutil-ytdlp-pot-provider/server && npm ci && npx tsc
   ```
   Verify with `yt-dlp -v <url> 2>&1 | grep pot` — you want `script-node` / `script-deno` listed as `(external)` (not `unavailable`). Plugin and server versions must match (both `1.3.1` here). No long-running daemon: the plugin invokes the built `generate_once.js` per download (script mode).

### X / Twitter Upload

The same binary also posts to X / Twitter (native video, with a frame-image + link fallback). Register an app at https://developer.x.com as a **Web App (confidential client)** with **app permissions = Read and write** and redirect URI `http://localhost:8092/callback`. Put the OAuth 2.0 Client ID + Secret in `twitter_credentials.json` (gitignored): `{"client_id": "...", "client_secret": "..."}`.

```bash
# First time: authenticate with X (opens browser for OAuth2 + PKCE)
./li_push_rs/target/release/li_push --auth-twitter

# Post a random Enhanced 4K short to X only
./li_push_rs/target/release/li_push --random-short --twitter-only

# Post a specific video to X only
./li_push_rs/target/release/li_push "https://www.youtube.com/watch?v=VIDEO_ID" --twitter-only

# Post to BOTH LinkedIn and X
./li_push_rs/target/release/li_push video.mp4 --title "My Video" --twitter
```

OAuth 2.0 Authorization-Code-with-PKCE flow (`--auth-twitter`), token in `twitter_token.json`, scopes `tweet.read tweet.write users.read media.write offline.access`. Posts **native video** via X's v2 chunked media upload (`/2/media/upload/initialize` → `/{id}/append` → `/{id}/finalize` → poll `STATUS`). Because X rejects video above **1920×1200** (the Da Vaz sources are Enhanced 4K), it first ffmpeg-transcodes to an X-friendly spec (H.264 High / yuv420p, longest edge ≤1280, 30 fps, AAC); if native upload still fails it falls back to a representative JPEG frame + the video link. The tweet caption is `title` + the original-video link (capped to 280 chars). Separate dedup log at `logs/li_push_twitter_log.jsonl` so `--random-short --twitter-only` tracks X posts independently of LinkedIn.

**X's 2-minute video cap (and the trim that works around it).** Non-premium X accounts cannot post video longer than 2 minutes, and X does not say so until the very last step: the chunked upload completes, processing reports `succeeded`, and then `POST /2/tweets` returns

```
403 {"detail":"This user is not allowed to post a video longer than 2 minutes."}
```

This is an *account-tier* limit, not an encoding problem — no transcode setting lifts it, and only X Premium removes it. It is the reason the Enhanced 4K **shorts** post as native video while every **full-length** video used to degrade to a single still frame plus a link.

`post_to_twitter` therefore probes the duration (`probe_duration_secs`, ffprobe) and, above 120s, adds `-t 118` to the transcode it already has to run for X's resolution and codec limits — so the trim costs nothing extra. X gets the first two minutes as real video instead of a still. The cut is 118s rather than 120s because the limit is "*longer* than 2 minutes" and ffmpeg cuts on frame boundaries; a file landing a few milliseconds over is refused only at tweet creation, after the entire upload has been spent.

A trimmed post's caption reads:

```
<title>

First 2 minutes — full video: <link>
```

where that link is the **Enhanced 4K upload, not the pre-enhancement original**. Everywhere else the convention is to always credit the original, but a trimmed post promises the full version of the excerpt the viewer just watched — pointing "full video" at a different, lower-quality edit would be misleading. Untrimmed posts keep the original-link convention, and the LinkedIn commentary carries the `Original:` link either way. If the transcode itself fails on an over-length video, the native attempt is skipped rather than uploading a file X is certain to reject.

Verified 2026-08-21: `TzMvazqITUk` (286s) published natively after trimming, where the untrimmed 5:23 and 4:17 videos had both 403'd at tweet creation.

**Don't use the token the X console generates.** The console's "Generate" button for OAuth 2.0 user tokens hands out an access + refresh token with a fixed scope list that has **no `media.write`** (and no `offline.access`). Such a token reads the account fine (`GET /2/users/me` → 200) and could tweet text, but every media upload — video *and* the fallback image — answers a bare `403 {"title":"Forbidden","detail":"Forbidden"}` with nothing naming the missing scope. The scope list is shown under the token in the console; if `media.write` is not in it, the token cannot post video. Only the `--auth-twitter` browser flow requests the right scopes, and it needs the client secret. X shows that secret once, at creation; afterwards it is masked and can only be regenerated, which invalidates every other machine's `twitter_credentials.json`.

**`402 credits depleted`** means the developer account that owns the app has no credits left — the upload is accepted segment by segment and the refusal comes at `finalize` (and again at `POST /2/tweets` for the image fallback). Reads keep working, so a 200 from `/2/users/me` proves nothing. Top up at https://console.x.com on the account that owns the app whose client ID is in `twitter_credentials.json`, then simply rerun; seen 2026-08-31 and again 2026-10-07. With `--twitter` the LinkedIn post is already live by then, but its log entry stays uncommitted: commit `logs/li_push_log.jsonl` by hand, and after the top-up post the same video with `li_push --twitter-only -- <ID>`.

The batch-of-N anti-pattern (`wait` for all 4 GPUs, then start next 4) wastes GPU time — fast-finishing GPUs sit idle waiting for the slowest one. On a 4x RTX 5090 instance at $1.35/hr, this caused 3 GPUs to idle for 2+ hours (~$2.70 wasted). The flock-based queue keeps all GPUs busy continuously.

**OOM-Kill recovery:** With 4 parallel HD videos (1920x1200), RAM usage can hit 400GB+ and Linux OOM-killer may kill processes. Do NOT use `/proc/environ` to detect GPU assignments — it has race conditions (new process hasn't set `CUDA_VISIBLE_DEVICES` yet when monitor checks, causing 2 processes on same GPU). Use **PID-files per GPU** instead.

**Don't let ffmpeg block GPUs:** `enhance_gpu.py` runs upscaling → reassembly → upload in one process. During ffmpeg reassembly (CPU-only), the GPU is idle. On multi-GPU instances, start the next video on a free GPU immediately — don't wait for reassembly/upload to finish.

**Disk management for parallel HD jobs:** On disk-constrained instances (e.g. 500 GB, 4 GPUs), frames_in that already have a corresponding frame_out can be safely deleted to free space — enhance_gpu.py normally deletes them during upscaling, but with parallel jobs the disk fills before cleanup happens. The resume-aware disk check (`enhance_gpu.py`) now counts existing frames_in as reclaimable space, so resumed jobs don't falsely fail the disk check.

**Sizing guide for Sichuan-type instances (500 GB, 4x RTX 5090):**

| Resolution | Max duration per video at 4 GPUs parallel |
|-----------|------------------------------------------|
| 1920x1200 2x | ~5 min |
| 960x720 2x | ~17 min |
| 640x480 4x | ~30 min |

For longer HD videos (>5 min), use single-GPU instances with 1.5-2.5 TB disk. Move shorter 960x720 and 720x1280 videos (≤1.6 MP) from single-GPU RTX 5090 queues to multi-GPU RTX 4090 instances — RTX 4090 handles these without tiling and is cheaper.

**Pre-download and pre-extract frames** on instances with idle CPUs to eliminate GPU wait time. But extract **one video at a time** — 37 parallel ffmpeg extractions saturated the CPU and dropped GPU upscaling from 0.5 fps to 0.2 fps on Oregon.

### GPU Power Limit & Variant Comparison

GPU power limit directly impacts Real-ESRGAN performance. "Max-Q" / workstation variants throttle under sustained load:

| GPU | Power | Clock | fps (1920x1200, tile=512) | $/hr |
|-----|-------|-------|---------------------------|------|
| **GH200 Grace Hopper (96GB)** | **900W (292W actual)** | **1980 MHz** | **0.74 fps** | **$2.26** |
| RTX Pro 6000 S (Server, 96GB) | 600W (354W actual) | 2430 MHz | 0.62 fps | $0.73 |
| B200 (Datacenter, 179GB) | 1000W (205W actual) | 1965 MHz | 0.57 fps | $3.13 |
| RTX 5090 (Gaming, 32GB) | 575W (262W actual) | 3090 MHz | **0.51 fps** | **$0.76** |
| H100 PCIe (Datacenter, 80GB) | 350W (147W actual) | 1755 MHz | 0.46 fps | $1.90 |
| RTX Pro 6000 WS (Max-Q, 96GB) | 300W (280W actual) | 3090 MHz | 0.44 fps | $1.20 |

The pre-flight check now queries `nvidia-smi` for `power.limit` and warns about low-power GPU variants.

### Tiling vs No-Tile Performance

Counter-intuitively, **tiling is faster than no-tile** for high-resolution inputs. RealESRGAN processes at 4x internally, so 1920x1200 becomes 7680x4800 — processing this as one image is slower than 12 smaller tiles:

| Mode | 1920x1200 on RTX 5090 (32GB) | 1920x1200 on Pro 6000 (96GB) |
|------|------------------------------|------------------------------|
| tile=512 | **0.56 fps** | **0.62 fps** |
| no-tile | 0.13 fps (VRAM swapping) | 0.13 fps (compute bottleneck) |

### ncnn-vulkan: NOT Viable on Cloud GPUs

Tested extensively — **ncnn-vulkan does not work for cloud GPU upscaling**:

| Approach | Result | fps |
|----------|--------|-----|
| Pre-built binary (2022) | Fails — doesn't know Blackwell GPUs | — |
| Self-compiled from source | Vulkan ICD fails in Docker (`vkCreateInstance -9`) | — |
| Custom Docker image with `NVIDIA_DRIVER_CAPABILITIES=all` | Vulkan detects GPU but ncnn falls back to CPU | 0.005 fps |
| **PyTorch/CUDA (our approach)** | **Works perfectly** | **0.56-0.62 fps** |

A Docker image with ncnn-vulkan is available at `ghcr.io/zdavatz/realesrgan-ncnn-vulkan:latest` for testing, but **PyTorch/CUDA is 125x faster** on Blackwell GPUs. Always use `enhance_gpu.py` for cloud upscaling.

### RTX 5090 Optimization Benchmarks (1920x1200, 2x scale)

Comprehensive testing of all PyTorch/CUDA optimizations on RTX 5090:

| Optimization | fps | vs baseline | Notes |
|---|---|---|---|
| **tile=512 FP16 (baseline)** | **0.45** | — | Our current config |
| tile=256 FP16 | 0.43 | -4% | More tiles = more overhead |
| tile=384 FP16 | 0.44 | -2% | |
| tile=768 FP16 | 0.3 | -33% | 22GB VRAM — exceeds GPU L2 cache, slower |
| tile=1024 FP16 | 0.2 | -56% | 29.7GB VRAM — even slower despite fewer tiles |
| tile=512 FP32 | 0.27 | -40% | FP16 is much faster |
| tile=512 pad=0 | 0.47 | **+5%** | Slightly faster but may cause tile artifacts |
| cudnn.benchmark + TF32 | 0.44 | 0% | No effect on Real-ESRGAN |
| torch.compile() | — | — | Not compatible with Real-ESRGAN tiling |

**Key findings:** (1) Real-ESRGAN is framework-limited, not GPU-limited. The RTX 5090 only draws 208W of its 575W TDP at 1920x1200 — the GPU is idle 64% of the time waiting for PyTorch/CPU overhead. (2) **GPU L2 cache is the bottleneck for tile size**, not VRAM capacity. tile=512 (6.5GB) fits in cache → fast. tile=768+ (22-30GB) overflows cache → slower despite using more VRAM. More VRAM usage ≠ more performance.

### Alternative Approaches Tested (all slower than baseline)

| Approach | fps | vs baseline | Why it failed |
|---|---|---|---|
| **Sequential Python tile=512 (baseline)** | **0.6** | — | **Best approach** |
| Python 3-thread prefetch pipeline | 0.3 | -50% | `upsampler.enhance()` holds GIL, threading adds overhead. On fast CPUs (Ryzen 9950X), I/O is not the bottleneck — GPU is. |
| ONNX Runtime CUDA EP (Rust `upscale_rs`) | 0.0 | — | CUDA EP silently fails on RTX 5090 (Blackwell/sm_120), falls back to CPU. ORT 1.24 lacks Blackwell support. cuDNN installed, libs present — still no GPU. |
| ONNX Runtime TensorRT EP (Rust) | 0.01 | -98% | TensorRT compiles a separate engine for each unique tensor shape. With tile=512 + padding, edge tiles vary in size → 6-12 engine compilations per frame (each 30-60s). |
| tile=768 (more VRAM) | 0.3 | -50% | 22GB VRAM — exceeds GPU L2 cache |
| tile=1024 (even more VRAM) | 0.2 | -67% | 29.7GB VRAM — cache thrashing |

**Conclusion: Sequential Python with tile=512 is optimal.** The GPU is the bottleneck at 0.6 fps/GPU on RTX 5090 (Ryzen 9950X). Neither Rust, ONNX Runtime, TensorRT, threading, nor larger tiles improve performance. Multi-GPU scaling (gpu_scheduler with segment splitting) is the only way to increase total throughput.

Per-resolution performance on RTX 5090 (tile=512, FP16):

| Resolution | MP | fps | GPU Power Draw |
|---|---|---|---|
| 640x480 (SD) | 0.31 | **3.27** | 340W (59% TDP) |
| 960x720 | 0.69 | 1.47 | 281W (49% TDP) |
| 1280x720 | 0.92 | 1.15 | 325W (57% TDP) |
| 1920x1080 | 2.07 | 0.48 | 227W (39% TDP) |
| 1920x1200 | 2.30 | 0.44 | 208W (36% TDP) |

## Performance Reference

| Hardware | Per frame | 11 min video (~16k frames) | Cost |
|----------|-----------|---------------------------|------|
| M5 (10 GPU cores) | ~10s | ~45h | — |
| M3 Ultra (76 GPU cores) | ~1.5-2s | ~7-9h | — |
| RTX 4090 (TensorDock, CUDA) | ~0.4s | ~1.8h | ~$0.74 |
| RTX 5090 (vast.ai, CUDA) | ~0.6s | ~2.7h | ~$1.07/hr |
| A100 80GB (NOT recommended) | ~14s | ~62h | ~$66 |
| L4 (Google Cloud, CUDA) | ~2s | ~9h | ~$6.30 |
| H200 NVL (RunPod, CUDA) | ~1-1.5s | ~5-6h | ~$17-20 |

### Cloud GPU Providers

- **[vast.ai](https://vast.ai)**: Fastest boot with slim Docker image (`ghcr.io/zdavatz/realesrgan-benchmark:latest` — all deps pre-installed, ~1-4min startup). RTX 4090 from ~$0.27/hr, RTX 5090 from ~$0.34/hr. CLI: `pip install vastai`. Use `vast_batch.sh` for automated batch processing. Dashboard accessible at `http://<ssh-host>:<ssh-port+1>` (e.g. SSH on `ssh9.vast.ai:32970` → dashboard at `http://ssh9.vast.ai:32971`). No SSH tunnel needed. **ALWAYS use verified hosts** — unverified hosts may kill long-running processes after ~1h, wasting all upscaling work and money.
- **[TensorDock](https://tensordock.com)**: SSH VMs with auto-sized disk, pip-based setup (~3-5min). RTX 4090 at ~$0.33-0.50/hr (SD videos), RTX 5090 at ~$0.54-0.80/hr (HD videos). Auto-detects GPU arch and installs correct PyTorch version. Proven: 2.6-2.9 fps on SD-4x, queue 10+ videos per instance. Use `tensordock_batch.sh`.
- **[RunPod](https://runpod.io)**: **NOT WORKING** (as of 2026-03-18). Pods show "RUNNING" but never actually start — uptime stays 0, no SSH ports assigned. Tested with RTX Pro 6000 Blackwell (96GB, $1.69/hr) and RTX 5090, multiple datacenters, various Docker images, with/without network volumes. Platform-level issue. `runpod_launch.sh` script exists but is unusable until RunPod fixes this.
- **[Packet.ai](https://packet.ai)**: GPU aggregator (by hosted.ai). **DEPLOYMENT API BROKEN** (as of 2026-03-18). Lists offers correctly (B300 262GB from $3.45/hr, H100 80GB from $0.92/hr, RTX Pro 6000 96GB from $0.83/hr) but POST /deployments returns INTERNAL_ERROR for all GPUs, all regions, all providers. Bug report sent. Requires $50 minimum wallet balance.
- **[Lambda Labs](https://lambdalabs.com)**: **NOT SUITABLE**. No consumer GPUs (only A10/A100/H100/B200/GH200), perpetually sold out (zero capacity across all regions as of 2026-03-18), and expensive ($1.48-$6.08/hr for single GPU). Datacenter GPUs are proven unsuitable for Real-ESRGAN.
- **[Hyperstack](https://hyperstack.cloud)**: Bare-metal VMs (NexGenCloud). H100 PCIe benchmarked: **0.46 fps at $1.90/hr** — not cost-effective vs RTX 5090. Only datacenter GPUs (no RTX 4090/5090). Useful for Docker-based testing with `docker run --gpus all ghcr.io/zdavatz/realesrgan-benchmark:latest`.
- **[RunCrate](https://runcrate.ai)**: GPU aggregator. No REST API — dashboard only (app.runcrate.ai). Docker images supported. **GH200 Grace Hopper benchmarked: 0.74 fps — fastest GPU tested** (ARM64, $2.26/hr). RTX Pro 6000 S also tested (0.62 fps). GPUs: RTX 4090 $0.36/hr, RTX 5090 $0.55/hr, GH200 $2.26/hr. $10 free credits.
- **[Spheron](https://spheron.network)**: **NOT SUITABLE**. API access requires Enterprise plan with $2,500 minimum credit purchase. Not viable when vast.ai/TensorDock offer the same GPUs at $0.34-1.35/hr with no minimum.
- **[Google Cloud](https://cloud.google.com)**: Always available. L4 at ~$0.70/hr. Use `gcp_setup.sh` for one-command setup. Requires GPUS_ALL_REGIONS quota for new projects.

**Note**: On cloud instances, always use the Python/CUDA approach (`enhance_gpu.py`). The ncnn-vulkan binary does not work in Docker containers — Vulkan ICD fails or falls back to CPU (125x slower). See "ncnn-vulkan: NOT Viable on Cloud GPUs" above.

### Enhancement Status Check

Check which videos already have an Enhanced 4K version on YouTube:

```bash
# Check enhancement status (requires YouTube OAuth credentials)
python3 check_enhanced.py       # finds enhanced vs missing videos
python3 fetch_missing_videos.py  # fetches actual resolution for missing videos

# Auto-close GitHub issues for uploaded Enhanced 4K videos
python3 close_enhanced_issues.py          # dry-run (shows what would be closed)
python3 close_enhanced_issues.py --close  # actually close matching issues
# Handles emoji titles, HTML entities, possessives, and fuzzy matching
```

Results are saved to:
- `enhanced_status.json` — summary of enhanced vs non-enhanced videos
- `not_enhanced.json` — detailed list with youtube_id, resolution, GPU requirement per video
- `not_enhanced_rtx4090.json` — SD videos for RTX 4090 (72 videos, 24.8h, 4x upscale)
- `not_enhanced_rtx5090.json` — HD videos for RTX 5090 (143 videos, 33.5h, 2x upscale)

### Video Metadata (JSON)

Fetch metadata for individual videos and save as `json/<video_id>.json`:

```bash
# Fetch one or more videos
./fetch_video_json.sh BR5U-miBmt4 wjAkVoSN8jE

# Re-fetch (delete existing first)
rm json/BR5U-miBmt4.json && ./fetch_video_json.sh BR5U-miBmt4
```

Each JSON file contains: title, description, channel, upload_date, resolution, duration, fps, megapixels, definition (hd/sd), recommended scale (2x/4x), recommended GPU (RTX 4090/RTX 5090), view_count, categories, tags, and thumbnail URL. The Rust dashboard reads these files instead of a static `video_queue.json`.

### Data Files

- **`blacklist_machines.txt`** — vast.ai machine IDs that failed or were too slow. `deploy.sh` skips these when searching for instances. Format: `machine_id  # reason`.
- **`cached_machines.txt`** — Benchmark scores for tested machines. Auto-updated by `deploy.sh` after successful deploy. Used for time estimates. Format: `machine_id  bench_score  # location — GPU — CPU`.
- **`enhanced_status.json`** — Tracking status of all 226 Da Vaz videos (which have Enhanced 4K versions on YouTube). Updated by `check_enhanced.py`.
- **[`csv/davaz_enhanced_complete.csv`](csv/davaz_enhanced_complete.csv)** — Complete overview of all Enhanced 4K videos in 4 sections: (1) all 251 Enhanced videos on YouTube, (2) 221 mapped Original → Enhanced pairs, (3) 33 unmapped Enhanced videos (duplicates/v1/v2/v3), (4) 9 open issues without Enhanced version.

### YouTube API Quota

The YouTube Data API v3 has a default quota of **10,000 units/day** (resets at midnight Pacific Time = 07:00 UTC). API call costs:

| Operation | Units |
|-----------|-------|
| `videos.insert` (upload) | 100 |
| `search.list` | 100 |
| `videos.list`, `channels.list` (read) | 1 |
| Write operations (update/delete) | 50 |

With ~150 units per video (100 for upload + metadata/list calls), the budget is **~66 uploads/day** across all instances sharing the same OAuth credentials.

When quota is exceeded, `youtube_upload.py` fails with `quotaExceeded` error but **upscaling continues unaffected** — enhanced MKVs stay on disk for retry after quota reset. Monitor usage at [Google Cloud Console → YouTube Data API v3 → Quotas](https://console.cloud.google.com/apis/api/youtube.googleapis.com/quotas).

A `retry_uploads.sh` script is deployed on all instances to automatically retry failed uploads after quota reset. It scans job dirs for enhanced MKVs without `.uploaded` marker, extracts video IDs from logs, and uploads them. Scheduled daily at 07:05 UTC via cron on TensorDock (full Ubuntu) or `sleep`-based timer on vast.ai (Docker containers lack crontab).

## License

GPL-3.0
