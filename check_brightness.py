#!/usr/bin/env python3
"""Compare the average brightness of each Enhanced 4K upload with its original.

gpu_scheduler's brightness matching (until 2026-12-10) compared output frames with the
last 10 input frames (the rest are deleted by upscale.py in single-GPU mode) and had the
gamma direction inverted, so many uploads got a wrong `eq=gamma=` (0.5..2.0) at reassembly.
This measures every row of csv/davaz_enhanced_list.csv: both videos are downloaded at the
lowest resolution, one frame every 10 s is sampled, and the mean luma is compared.

The `fix_gamma` column is the ffmpeg `eq=gamma=` value that maps the Enhanced 4K's average
back onto the original's (ffmpeg: out = in^(1/gamma), so fix_gamma = ln(enh)/ln(orig)).

Stdlib only. Resumable: rows already in the output CSV are skipped.
Usage: ./check_brightness.py [--out csv/brightness_check.csv] [--jobs 3] [--only ID,ID]
       --only re-measures those rows even if already done (replacing their result).
"""
import argparse, csv, math, os, re, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor, as_completed

FIELDS = ["title", "original", "enhanced", "dur_orig", "dur_enh",
          "y_orig", "y_enh", "fix_gamma", "verdict"]


def vid(url):
    m = re.search(r"(?:v=|youtu\.be/|shorts/)([\w-]{11})", url or "")
    return m.group(1) if m else ""


def measure(yt_id, tmp):
    """Return (duration_s, mean_luma) of a YouTube video, or raise."""
    out = os.path.join(tmp, yt_id)
    r = subprocess.run(["yt-dlp", "-q", "--no-warnings", "-f", "worstvideo[height>=144]/worst",
                        "-o", out + ".%(ext)s", "--", yt_id],
                       capture_output=True, text=True, timeout=1800)
    files = [f for f in os.listdir(tmp) if f.startswith(yt_id + ".")]
    if r.returncode != 0 or not files:
        raise RuntimeError((r.stderr.strip().splitlines() or ["download failed"])[-1][:120])
    path = os.path.join(tmp, files[0])
    try:
        # 1 frame/10 s, but at least ~30 samples: a 15 s short at 1/10 gave 2 frames,
        # and "enter BHUTAN" was flagged 77→47 while both versions look identical
        pr = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration",
                             "-of", "csv=p=0", path], capture_output=True, text=True)
        try:
            rate = min(5.0, max(0.1, 30.0 / float(pr.stdout.strip())))
        except ValueError:
            rate = 0.1
        r = subprocess.run(["ffmpeg", "-hide_banner", "-i", path, "-vf",
                            "fps=%.4f,scale=160:-2,signalstats,metadata=print:key=lavfi.signalstats.YAVG" % rate,
                            "-f", "null", "-"], capture_output=True, text=True, timeout=1800)
        ys = [float(v) for v in re.findall(r"YAVG=([\d.]+)", r.stderr)]
        d = re.search(r"Duration: (\d+):(\d+):([\d.]+)", r.stderr)
        dur = int(d.group(1)) * 3600 + int(d.group(2)) * 60 + float(d.group(3)) if d else 0
    finally:
        os.remove(path)
    if not ys:
        raise RuntimeError("no frames measured")
    return dur, sum(ys) / len(ys)


def check(row):
    o, e = vid(row["Original"]), vid(row["Enhanced 4K"])
    res = {"title": row["Title"], "original": o, "enhanced": e}
    with tempfile.TemporaryDirectory() as tmp:
        try:
            res["dur_orig"], yo = measure(o, tmp)
            res["dur_enh"], ye = measure(e, tmp)
        except Exception as ex:  # noqa: BLE001 — report and keep going
            res["verdict"] = "error: %s" % ex
            return res
    res["y_orig"], res["y_enh"] = "%.1f" % yo, "%.1f" % ye
    if abs(res["dur_orig"] - res["dur_enh"]) > max(5, 0.05 * res["dur_orig"]):
        res["verdict"] = "duration mismatch"
    elif 0 < yo < 255 and 0 < ye < 255:
        g = math.log(ye / 255) / math.log(yo / 255)
        res["fix_gamma"] = "%.3f" % g
        res["verdict"] = "ok" if abs(ye - yo) <= 4 else ("too bright" if ye > yo else "too dark")
    res["dur_orig"], res["dur_enh"] = "%.0f" % res["dur_orig"], "%.0f" % res["dur_enh"]
    return res


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--csv", default="csv/davaz_enhanced_list.csv")
    ap.add_argument("--out", default="csv/brightness_check.csv")
    ap.add_argument("--jobs", type=int, default=3)
    ap.add_argument("--only", default="", help="comma-separated Enhanced 4K IDs")
    a = ap.parse_args()

    done = set()
    if os.path.exists(a.out):
        with open(a.out, newline="") as f:
            done = {r["enhanced"] for r in csv.DictReader(f) if not r["verdict"].startswith("error")}
    only = set(filter(None, a.only.split(",")))
    with open(a.csv, newline="") as f:
        rows = [r for r in csv.DictReader(f)
                if vid(r["Original"]) and vid(r["Enhanced 4K"])
                and vid(r["Original"]) != vid(r["Enhanced 4K"])
                and (vid(r["Enhanced 4K"]) not in done or vid(r["Enhanced 4K"]) in only)
                and (not only or vid(r["Enhanced 4K"]) in only)]
    print("%d rows to check (%d already done)" % (len(rows), len(done)), flush=True)

    # keep only the last good result per video; errors are retried next run
    existing = []
    if os.path.exists(a.out):
        with open(a.out, newline="") as f:
            existing = [r for r in csv.DictReader(f) if not r["verdict"].startswith("error")
                        and r["enhanced"] not in only]
    with open(a.out, "w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=FIELDS)
        w.writeheader()
        w.writerows(existing)
        f.flush()
        with ThreadPoolExecutor(a.jobs) as ex:
            futs = [ex.submit(check, r) for r in rows]
            for n, fut in enumerate(as_completed(futs), 1):
                r = fut.result()
                w.writerow(r)
                f.flush()
                print("[%d/%d] %-10s %s→%s  gamma %s  %s" % (
                    n, len(rows), r.get("verdict", ""), r.get("y_orig", "-"), r.get("y_enh", "-"),
                    r.get("fix_gamma", "-"), r["title"]), flush=True)


if __name__ == "__main__":
    sys.exit(main())
