#!/bin/bash
# self_destroy.sh — runs ON a vast.ai instance and destroys it once the queue is
# finished: at least one job uploaded ("deleted job directory" in upload.log),
# no JSON left in ~/json, no job directory left in ~/jobs, no ffmpeg running —
# and all of that still true on a second check IDLE_CONFIRM seconds later.
#
# Started by restart.sh when /root/.vast_api_key exists. Instance id comes from
# $1, else ~/instance_meta.json ("instance_id"), else $CONTAINER_ID (set by vast.ai).
# Uses DELETE (destroy), not PUT state=stopped: a stopped instance keeps billing
# its disk (at $1/GB/month a 500 GB disk is $0.69/h).
#
# Usage: nohup ./self_destroy.sh [INSTANCE_ID] >> self_destroy.log 2>&1 < /dev/null &

H="${HOME:-/root}"
POLL="${POLL:-120}"
IDLE_CONFIRM="${IDLE_CONFIRM:-600}"

INST="${1:-}"
[[ -z "$INST" ]] && INST=$(python3 -c "import json; print(json.load(open('$H/instance_meta.json')).get('instance_id',''))" 2>/dev/null)
[[ -z "$INST" ]] && INST="${CONTAINER_ID:-}"
if [[ -z "$INST" ]]; then echo "$(date -u) no instance id — exiting"; exit 1; fi
if [[ ! -s "$H/.vast_api_key" ]]; then echo "$(date -u) no $H/.vast_api_key — exiting"; exit 1; fi
echo "$(date -u) watching instance $INST (poll ${POLL}s, confirm ${IDLE_CONFIRM}s)"

finished() {
    grep -q "deleted job directory" "$H/upload.log" 2>/dev/null || return 1
    compgen -G "$H/json/*.json*" >/dev/null && return 1
    [[ -n "$(find "$H/jobs" -mindepth 1 -maxdepth 1 -type d 2>/dev/null)" ]] && return 1
    pgrep -x ffmpeg >/dev/null && return 1
    return 0
}

while true; do
    if finished; then
        echo "$(date -u) queue looks finished — confirming in ${IDLE_CONFIRM}s"
        sleep "$IDLE_CONFIRM"
        if finished; then
            echo "$(date -u) destroying instance $INST"; tail -5 "$H/upload.log"
            for t in 1 2 3 4 5; do
                code=$(curl -s -o "$H/destroy_resp.txt" -w "%{http_code}" -X DELETE \
                    -H "Authorization: Bearer $(tr -d '[:space:]' < "$H/.vast_api_key")" \
                    -H "Content-Type: application/json" -d '{}' \
                    "https://console.vast.ai/api/v0/instances/$INST/")
                echo "$(date -u) DELETE -> $code $(cat "$H/destroy_resp.txt" 2>/dev/null)"
                [[ "$code" == "200" ]] && exit 0
                sleep 60
            done
            exit 1
        fi
        echo "$(date -u) new work appeared — keep watching"
    fi
    sleep "$POLL"
done
