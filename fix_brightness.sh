#!/bin/bash
# fix_brightness.sh — undo a wrong brightness correction on a whole Enhanced 4K upload.
#
# Until 2026-12-10 gpu_scheduler applied a wrong `eq=gamma=` (0.5..2.0) at reassembly
# (see check_brightness.py). The upscaled frames are long gone, but a uniform gamma is
# reversible: download the best rendition YouTube serves of the Enhanced 4K upload, apply
# the inverse gamma to every frame, and upload it as "... (Enhanced 4K v1)".
#
# Usage:
#   ./fix_brightness.sh <enhanced-id> <original-id> <gamma> [--suffix v1] [--no-upload]
#   gamma: the `fix_gamma` value from csv/brightness_check.csv
#          (ffmpeg: out = in^(1/gamma); < 1 darkens, > 1 brightens)
#
# Example (070c KMARA, uploaded with gamma 2.0):
#   ./fix_brightness.sh Z6KPFqigav8 qSgiCb2aJa4 0.5
#
# Runs on a cloud CPU instance (the best rendition of a 30-minute film is ~19 GB, 93 Mbit/s).
# Needs yt-dlp (with deno for `--remote-components ejs:github`), ffmpeg, and
# ~/youtube_upload + client_secret.json + youtube_token.json next to it for the upload.
set -euo pipefail

[ $# -lt 3 ] && { sed -n 2,20p "$0" | sed 's/^# \{0,1\}//'; exit 1; }
ENH_ID="$1"; ORIG_ID="$2"; GAMMA="$3"; shift 3
SUFFIX="v1"; UPLOAD=1
while [ $# -gt 0 ]; do
    case "$1" in
        --suffix) SUFFIX="$2"; shift 2 ;;
        --no-upload) UPLOAD=0; shift ;;
        *) echo "Unknown option: $1"; exit 1 ;;
    esac
done

WORK="$HOME/jobs/${ENH_ID}_brightness"
mkdir -p "$WORK"
SRC="$WORK/${ENH_ID}.mkv"
OUT="$WORK/${ENH_ID}_gamma.mkv"
URL="https://www.youtube.com/watch?v=${ENH_ID}"

# 1. Download the best rendition (+ check it is complete — see the truncation lesson in preparer)
if [ ! -s "$SRC" ]; then
    echo "[1/3] Downloading $ENH_ID (best rendition) ..."
    yt-dlp --remote-components ejs:github -f "bv*+ba/b" --merge-output-format mkv \
        -o "$SRC" -- "$ENH_ID"
fi
YT_DUR=$(yt-dlp --remote-components ejs:github --print duration -- "$ENH_ID" 2>/dev/null || echo 0)
SRC_DUR=$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$SRC")
if [ "$(echo "$SRC_DUR < $YT_DUR * 0.95" | bc -l)" = 1 ]; then
    echo "ERROR: download is ${SRC_DUR}s of ${YT_DUR}s — truncated, deleting it"
    rm -f "$SRC"; exit 1
fi
echo "  $(ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,width,height -of csv=p=0 "$SRC"), ${SRC_DUR}s"

# 2. Inverse gamma on every frame
echo "[2/3] Re-encoding with eq=gamma=$GAMMA ..."
ffmpeg -y -loglevel warning -stats -i "$SRC" -map 0:v:0 -map 0:a? \
    -vf "eq=gamma=$GAMMA" -c:v libx264 -crf 18 -preset medium -pix_fmt yuv420p \
    -c:a copy "$OUT"
OUT_DUR=$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$OUT")
echo "  Output: $(du -h "$OUT" | cut -f1), ${OUT_DUR}s"
if [ "$(echo "$OUT_DUR < $SRC_DUR * 0.99" | bc -l)" = 1 ]; then
    echo "ERROR: output shorter than input — not uploading"; exit 1
fi

[ "$UPLOAD" = 0 ] && { echo "Done (no upload): $OUT"; exit 0; }

# 3. Upload, title = original title + "(Enhanced 4K <suffix>)", description/tags copied from the original
ORIG_TITLE=$(yt-dlp --remote-components ejs:github --print title -- "$ORIG_ID" 2>/dev/null)
ORIG_TITLE=$(echo "$ORIG_TITLE" | sed -E 's/ *\(Enhanced 4K[^)]*\)//g')
TITLE="$ORIG_TITLE (Enhanced 4K $SUFFIX)"
echo "[3/3] Uploading as: $TITLE"
cd "$HOME"
./youtube_upload "$OUT" --video-id="$ORIG_ID" --title "$TITLE"
