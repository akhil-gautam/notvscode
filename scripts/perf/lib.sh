#!/usr/bin/env bash
# Shared helpers for perf scripts. Source this file; it sets no traps and runs nothing.

PERF_MINIMAL_PATH="/usr/bin:/bin:/usr/sbin:/sbin"

perf_py() {
	command python3 "$@"
}

# Guarded deletion: only removes a mktemp directory with the exact prefix we created.
perf_clean_dir() {
	local d=${1:-} pfx=${2:-}
	[ -n "$d" ] && [ -n "$pfx" ] || return 0
	case "$d" in
		"$PERF_WORK/$pfx."*) ;;
		*) return 0 ;;
	esac
	case "$d" in
		*..*) return 0 ;;
	esac
	rm -rf -- "$d"
}

require_perf_work() {
	if [ -z "${PERF_WORK:-}" ] || [ "$PERF_WORK" = "/" ]; then
		echo "perf: PERF_WORK must be set, non-empty, not / and not the home directory" >&2
		exit 2
	fi
	if ! perf_py - "$PERF_WORK" "${HOME:-}" <<'PY'
import os, sys, pwd
pw, home = sys.argv[1], sys.argv[2]
rpw = os.path.realpath(pw)
bad = rpw == "/"
if home and os.path.realpath(home) == rpw:
    bad = True
try:
    real_home = pwd.getpwuid(os.getuid()).pw_dir
    if os.path.realpath(real_home) == rpw:
        bad = True
except Exception:
    pass
sys.exit(1 if bad else 0)
PY
	then
		echo "perf: refusing unsafe PERF_WORK=$PERF_WORK" >&2
		exit 2
	fi
	if [ "${DRY_RUN:-0}" != "1" ] && [ ! -d "$PERF_WORK" ]; then
		mkdir -p "$PERF_WORK" || exit 2
	fi
}

resolve_binary() {
	local b=${1:-}
	[ -n "$b" ] || return 1
	case "$b" in
		*.app) printf '%s/Contents/MacOS/notvscode' "${b%/}" ;;
		*) if [ -d "$b" ]; then printf '%s/Contents/MacOS/notvscode' "${b%/}"; else printf '%s' "$b"; fi ;;
	esac
}

# Probe-format error report to a file (or stdout when target is empty or "-").
perf_write_error() {
	perf_py - "${1:-}" "${2:-perf}" "${3:-error}" <<'PY'
import json, os, sys
target, scenario, message = sys.argv[1], sys.argv[2], sys.argv[3]
doc = {"scenario": scenario, "metrics": {}, "error": message}
text = json.dumps(doc, separators=(",", ":")) + "\n"
if not target or target == "-":
    sys.stdout.write(text)
else:
    parent = os.path.dirname(target)
    if parent:
        os.makedirs(parent, exist_ok=True)
    with open(target, "w", encoding="utf-8") as f:
        f.write(text)
PY
}

# Exit 0 iff report is valid JSON with non-empty metrics and no error.
perf_report_clean() {
	perf_py - "${1:-}" <<'PY' 2>/dev/null
import json, sys
try:
    with open(sys.argv[1], encoding="utf-8") as f:
        d = json.load(f)
except Exception:
    sys.exit(1)
ok = (
    isinstance(d, dict)
    and d.get("error") is None
    and isinstance(d.get("metrics"), dict)
    and len(d["metrics"]) > 0
)
sys.exit(0 if ok else 1)
PY
}

# Recursively collect root + descendant pids via parent-pid links (never by process name).
perf_tree_pids() {
	local root=${1:-}
	case "$root" in
		''|*[!0-9]*) return 0 ;;
	esac
	local all=" $root " cur="$root" next="" p kids k depth=0
	while [ -n "$cur" ] && [ "$depth" -lt 32 ]; do
		next=""
		for p in $cur; do
			kids=$(pgrep -P "$p" 2>/dev/null || true)
			for k in $kids; do
				case "$k" in
					''|*[!0-9]*) continue ;;
				esac
				case "$all" in
					*" $k "*) ;;
					*) all="$all$k "; next="$next $k " ;;
				esac
			done
		done
		cur="$next"
		depth=$((depth + 1))
	done
	printf '%s' "$all"
}

run_capped() (
	set +e
	if [ $# -lt 3 ]; then
		echo "run_capped: usage: run_capped <secs> <rss_mb> cmd..." >&2
		exit 2
	fi
	local secs=$1 rss_mb=$2
	shift 2
	case "$secs" in ''|0|*[!0-9]*) echo "run_capped: bad secs $secs" >&2; exit 2 ;; esac
	case "$rss_mb" in ''|0|*[!0-9]*) echo "run_capped: bad rss_mb $rss_mb" >&2; exit 2 ;; esac

	local poll=${RUN_CAPPED_POLL_SECS:-0.5}
	local grace=${RUN_CAPPED_KILL_GRACE:-1}
	local report=${PERF_ERROR_REPORT:-${NOTVSCODE_PROBE_OUT:-}}
	local scenario=${PERF_SCENARIO:-${NOTVSCODE_PROBE:-perf}}

	"$@" &
	local child=$!
	if [ -n "${RUN_CAPPED_PID_FILE:-}" ]; then
		printf '%s\n' "$child" > "$RUN_CAPPED_PID_FILE"
	fi

	local start_s now_s timed_out=0 capped=0 total_kb pids csv sep p v
	start_s=$(date +%s)

	while kill -0 "$child" 2>/dev/null; do
		now_s=$(date +%s)
		if [ $((now_s - start_s)) -ge "$secs" ]; then
			timed_out=1
			break
		fi
		pids=$(perf_tree_pids "$child")
		csv=""
		sep=""
		for p in $pids; do
			csv="$csv$sep$p"
			sep=","
		done
		total_kb=0
		if [ -n "$csv" ]; then
			for v in $(PERF_WATCHDOG_PS=1 ps -o rss= -p "$csv" 2>/dev/null); do
				case "$v" in ''|*[!0-9]*) continue ;; esac
				total_kb=$((total_kb + v))
			done
		fi
		if [ "$total_kb" -gt $((rss_mb * 1024)) ]; then
			capped=1
			break
		fi
		sleep "$poll"
	done

	if [ "$timed_out" -eq 0 ] && [ "$capped" -eq 0 ]; then
		wait "$child" 2>/dev/null
		exit $?
	fi

	local snapshot sp extra kill_list kp
	snapshot=$(perf_tree_pids "$child")
	for p in $snapshot $child; do
		case "$p" in ''|*[!0-9]*) continue ;; esac
		[ "$p" -le 1 ] && continue
		[ "$p" -eq "$$" ] && continue
		kill -TERM "$p" 2>/dev/null || true
	done
	sleep "$grace"

	kill_list="$snapshot $child"
	for sp in $snapshot; do
		case "$sp" in ''|*[!0-9]*) continue ;; esac
		extra=$(perf_tree_pids "$sp")
		kill_list="$kill_list $extra"
	done
	for kp in $kill_list; do
		case "$kp" in ''|*[!0-9]*) continue ;; esac
		[ "$kp" -le 1 ] && continue
		[ "$kp" -eq "$$" ] && continue
		kill -KILL "$kp" 2>/dev/null || true
	done
	for ((w = 0; w < 20; w++)); do
		kill -0 "$child" 2>/dev/null || break
		sleep 0.05
	done
	if ! kill -0 "$child" 2>/dev/null; then
		wait "$child" 2>/dev/null || true
	fi

	if [ "$timed_out" -eq 1 ]; then
		perf_write_error "$report" "$scenario" "deadline exceeded after ${secs}s"
		exit 124
	else
		perf_write_error "$report" "$scenario" "RSS cap exceeded (${rss_mb} MB)"
		exit 137
	fi
)

# macOS draws no window while the screen is locked, so a scenario that waits for a frame would
# only run into its deadline. PERF_IOREG lets the tests answer.
perf_screen_locked() {
	${PERF_IOREG:-/usr/sbin/ioreg} -n Root -d1 2>/dev/null | grep -q '"CGSSessionScreenIsLocked"=Yes'
}

# Fresh HOME/TMPDIR + env -i + minimal PATH launch of a probe scenario through run_capped.
# Args: bin scenario out secs rss_mb [probe_file] [large_file] [ready_file] [window_bounds] [hz]
run_probe_launch() (
	set +e
	if [ $# -lt 5 ]; then
		echo "run_probe_launch: bad argument count" >&2
		exit 2
	fi
	local bin=$1 scenario=$2 out=$3 secs=$4 rss_mb=$5
	local probe_file=${6:-} large_file=${7:-} ready_file=${8:-} bounds=${9:-} hz=${10:-}
	hz=${hz:-120}

	if [ "${DRY_RUN:-0}" = "1" ]; then
		printf 'HOME=%s/home.dry TMPDIR=%s/tmp.dry run_capped %s %s env -i HOME=%s/home.dry CFFIXED_USER_HOME=%s/home.dry TMPDIR=%s/tmp.dry PATH=%s NOTVSCODE_BACKGROUND=1 NOTVSCODE_PROBE=%s NOTVSCODE_PROBE_OUT=%s NOTVSCODE_PROBE_HZ=%s %s\n' \
			"$PERF_WORK" "$PERF_WORK" "$secs" "$rss_mb" "$PERF_WORK" "$PERF_WORK" "$PERF_WORK" "$PERF_MINIMAL_PATH" "$scenario" "$out" "$hz" "$bin"
		exit 0
	fi

	require_perf_work
	mkdir -p "$(dirname "$out")" || exit 3
	rm -f -- "$out"
	if perf_screen_locked; then
		perf_write_error "$out" "$scenario" "the screen is locked: no window is drawn"
		exit 3
	fi

	local home_dir tmp_dir
	home_dir=$(mktemp -d "$PERF_WORK/home.XXXXXX") || exit 3
	tmp_dir=$(mktemp -d "$PERF_WORK/tmp.XXXXXX") || { perf_clean_dir "$home_dir" home; exit 3; }
	trap 'perf_clean_dir "$home_dir" home; perf_clean_dir "$tmp_dir" tmp' EXIT

	# PERF_SETTINGS: the user settings.json this one launch reads.
	if [ -n "${PERF_SETTINGS:-}" ]; then
		local user_dir="$home_dir/Library/Application Support/notvscode"
		mkdir -p "$user_dir" && printf '%s\n' "$PERF_SETTINGS" > "$user_dir/settings.json" || exit 3
	fi

	# CFFIXED_USER_HOME: AppKit's preferences follow it, not HOME.
	local envs=(
		"HOME=$home_dir"
		"CFFIXED_USER_HOME=$home_dir"
		"TMPDIR=$tmp_dir"
		"PATH=$PERF_MINIMAL_PATH"
		"NOTVSCODE_BACKGROUND=1"
		"NOTVSCODE_PROBE=$scenario"
		"NOTVSCODE_PROBE_OUT=$out"
		"NOTVSCODE_PROBE_HZ=$hz"
	)
	[ -n "$probe_file" ] && envs+=("NOTVSCODE_PROBE_FILE=$probe_file")
	[ -n "$large_file" ] && envs+=("NOTVSCODE_PROBE_LARGE_FILE=$large_file")
	[ -n "$ready_file" ] && envs+=("NOTVSCODE_PROBE_READY=$ready_file")
	[ -n "$bounds" ] && envs+=("NOTVSCODE_WINDOW_BOUNDS=$bounds")

	PERF_ERROR_REPORT="$out" PERF_SCENARIO="$scenario" \
		run_capped "$secs" "$rss_mb" env -i "${envs[@]}" "$bin" > "$out.log" 2>&1
	local rc=$?

	if [ ! -s "$out" ]; then
		perf_write_error "$out" "$scenario" "no report"
		exit 3
	fi
	if [ "$rc" -ne 0 ]; then
		if perf_report_clean "$out"; then
			perf_write_error "$out" "$scenario" "probe exited with code $rc"
		fi
		exit 3
	fi
	if ! perf_report_clean "$out"; then
		if perf_py -c 'import json,sys; d=json.load(open(sys.argv[1])); sys.exit(0 if d.get("error") else 1)' "$out" 2>/dev/null; then
			exit 3
		fi
		perf_write_error "$out" "$scenario" "invalid report JSON"
		exit 3
	fi
	exit 0
)
