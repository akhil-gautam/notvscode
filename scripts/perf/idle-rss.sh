#!/usr/bin/env bash
# Launch `idle` under run_capped, wait for READY, sample RSS 3 times, take max KB / 1024 (Task 24).
# Writes probe-format idle_rss_mb JSON to $OUT (or stdout).
set -uo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=lib.sh
source "$SCRIPT_DIR/lib.sh"

require_perf_work

if [ $# -ne 1 ]; then
	echo "usage: idle-rss.sh <app-or-binary>" >&2
	exit 2
fi
BIN="$(resolve_binary "$1")" || exit 2
if [ ! -x "$BIN" ]; then
	echo "idle-rss.sh: binary not executable: $BIN" >&2
	exit 2
fi

OUT_TARGET="${OUT:-}"
if [ "${DRY_RUN:-0}" = "1" ]; then
	printf 'run_capped 90 1024 env -i HOME=%s/home.idle TMPDIR=%s/tmp.idle PATH=%s NOTVSCODE_BACKGROUND=1 NOTVSCODE_PROBE=idle NOTVSCODE_PROBE_OUT=%s %s\n' \
		"$PERF_WORK" "$PERF_WORK" "$PERF_MINIMAL_PATH" "$PERF_WORK/idle-probe.json" "$BIN"
	exit 0
fi

IW=$(mktemp -d "$PERF_WORK/idle-rss.XXXXXX") || exit 3
home_dir=$(mktemp -d "$PERF_WORK/home.XXXXXX") || { perf_clean_dir "$IW" idle-rss; exit 3; }
tmp_dir=$(mktemp -d "$PERF_WORK/tmp.XXXXXX") || {
	perf_clean_dir "$home_dir" home
	perf_clean_dir "$IW" idle-rss
	exit 3
}

app_pid=""
mon_pid=""
cleanup_idle() {
	if [ -n "$app_pid" ]; then
		case "$app_pid" in ''|*[!0-9]*) ;; *)
			kill -TERM "$app_pid" 2>/dev/null || true
			sleep 0.1
			kill -KILL "$app_pid" 2>/dev/null || true
			;;
		esac
	fi
	if [ -n "$mon_pid" ] && kill -0 "$mon_pid" 2>/dev/null; then
		wait "$mon_pid" 2>/dev/null || true
	fi
	perf_clean_dir "$home_dir" home
	perf_clean_dir "$tmp_dir" tmp
	perf_clean_dir "$IW" idle-rss
}
trap cleanup_idle EXIT

pidfile="$IW/app.pid"
ready="$IW/ready"
internal="$IW/idle-probe.json"
log="$IW/idle.log"
folder="${NOTVSCODE_PROBE_FILE:-$IW/ws}"
[ -d "$folder" ] || mkdir -p "$folder" 2>/dev/null || true

(
	PERF_ERROR_REPORT="$internal" PERF_SCENARIO=idle RUN_CAPPED_PID_FILE="$pidfile" \
		run_capped 90 1024 env -i \
			"HOME=$home_dir" "CFFIXED_USER_HOME=$home_dir" "TMPDIR=$tmp_dir" "PATH=$PERF_MINIMAL_PATH" \
			"NOTVSCODE_BACKGROUND=1" "NOTVSCODE_PROBE=idle" "NOTVSCODE_PROBE_OUT=$internal" \
			"NOTVSCODE_PROBE_FILE=$folder" "NOTVSCODE_PROBE_READY=$ready" \
			"$BIN" > "$log" 2>&1
) &
mon_pid=$!

fail_idle() {
	local msg=$1
	perf_write_error "$OUT_TARGET" idle-rss "$msg"
	exit 3
}

# Wait for child pid from run_capped.
for ((i = 0; i < 100; i++)); do
	[ -s "$pidfile" ] && break
	sleep 0.05
done
app_pid=$(cat "$pidfile" 2>/dev/null || true)
case "$app_pid" in ''|*[!0-9]*) fail_idle "idle child pid not reported" ;; esac

ready_timeout=${READY_TIMEOUT:-60}
start_s=$(date +%s)
while [ ! -f "$ready" ]; do
	if ! kill -0 "$app_pid" 2>/dev/null; then
		msg="idle process exited before ready"
		if [ -s "$internal" ]; then
			m=$(perf_py -c 'import json,sys; print(json.load(open(sys.argv[1])).get("error") or "")' "$internal" 2>/dev/null || true)
			[ -n "$m" ] && msg="$m"
		fi
		fail_idle "$msg"
	fi
	now_s=$(date +%s)
	if [ $((now_s - start_s)) -ge "$ready_timeout" ]; then
		fail_idle "idle ready timeout after ${ready_timeout}s"
	fi
	sleep 0.05
done

samples=${IDLE_SAMPLES:-3}
interval=${IDLE_SAMPLE_SECS:-2}
max_kb=0
for ((i = 1; i <= samples; i++)); do
	if ! kill -0 "$app_pid" 2>/dev/null; then
		fail_idle "idle process exited while sampling RSS"
	fi
	rss=$(ps -o rss= -p "$app_pid" 2>/dev/null | head -n 1 | tr -d ' \t')
	case "$rss" in ''|*[!0-9]*) fail_idle "cannot read RSS of idle process" ;; esac
	[ "$rss" -gt "$max_kb" ] && max_kb=$rss
	if [ "$i" -lt "$samples" ]; then sleep "$interval"; fi
done

# Stop the process tree we started by pid only (children included), then let run_capped reap.
tree=$(perf_tree_pids "$app_pid")
for p in $tree; do
	case "$p" in ''|*[!0-9]*) continue ;; esac
	[ "$p" -le 1 ] && continue
	[ "$p" -eq "$$" ] && continue
	kill -TERM "$p" 2>/dev/null || true
done
for ((i = 0; i < 40; i++)); do
	kill -0 "$app_pid" 2>/dev/null || break
	sleep 0.05
done
for p in $tree; do
	case "$p" in ''|*[!0-9]*) continue ;; esac
	[ "$p" -le 1 ] && continue
	[ "$p" -eq "$$" ] && continue
	kill -KILL "$p" 2>/dev/null || true
done
app_pid=""
for ((i = 0; i < 60; i++)); do
	kill -0 "$mon_pid" 2>/dev/null || break
	sleep 0.05
done

if [ -s "$internal" ] && perf_py -c 'import json,sys; d=json.load(open(sys.argv[1])); sys.exit(0 if d.get("error") else 1)' "$internal" 2>/dev/null; then
	m=$(perf_py -c 'import json,sys; print(json.load(open(sys.argv[1]))["error"])' "$internal")
	fail_idle "$m"
fi

perf_py - "$OUT_TARGET" "$max_kb" <<'PY'
import json, os, sys
out, kb = sys.argv[1], int(sys.argv[2])
mb = kb / 1024.0
text = json.dumps({"scenario": "idle", "metrics": {"idle_rss_mb": {"value": mb, "unit": "MB"}}}, separators=(",", ":")) + "\n"
if out:
    os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
    with open(out, "w", encoding="utf-8") as f:
        f.write(text)
else:
    sys.stdout.write(text)
PY
