#!/usr/bin/env bash
# Full perf job (Task 24 as amended by G-01..G-05, R1-R4):
# release build -> PERF_TARGET, fixtures (--prune) via run_capped, benches via run_capped,
# probe scenarios with fresh HOME/TMPDIR, idle-rss, cold-start, collect, du of target.
# DRY_RUN=1 prints the commands in order and changes nothing.
set -uo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"
# shellcheck source=lib.sh
source "$SCRIPT_DIR/lib.sh"

require_perf_work

DRY="${DRY_RUN:-0}"
PERF_TARGET="${PERF_TARGET:-$PERF_WORK/release-target}"
case "$PERF_TARGET" in
	""|"/") echo "run-all: bad PERF_TARGET $PERF_TARGET" >&2; exit 2 ;;
esac
case "$PERF_TARGET" in
	"$ROOT"|"$ROOT/"*|*"p7-target"*) echo "run-all: PERF_TARGET must not be inside the worktree or p7-target: $PERF_TARGET" >&2; exit 2 ;;
esac
if [ "$DRY" != "1" ]; then
	mkdir -p "$PERF_TARGET" || exit 2
	pt_phys="$(cd -P "$PERF_TARGET" && pwd -P)"
	case "$pt_phys" in
		"$ROOT"|"$ROOT/"*|*"p7-target"*) echo "run-all: PERF_TARGET resolves inside worktree/p7-target" >&2; exit 2 ;;
	esac
fi

export CARGO_TARGET_DIR="$PERF_TARGET"
export CARGO_INCREMENTAL=0
export CRITERION_HOME="$PERF_WORK/criterion"
export NV_PERF_CACHE="$PERF_WORK/cache"

OUT="${OUT:-$PERF_WORK/run.json}"
REPORTS="$PERF_WORK/probe-reports"
HZ="${NOTVSCODE_PROBE_HZ:-120}"
PROBE_BIN="$PERF_TARGET/release/notvscode"
PERF_GATE_BIN="$PERF_TARGET/release/perf-gate"

if [ "$DRY" != "1" ]; then
	mkdir -p "$CRITERION_HOME" "$NV_PERF_CACHE" "$REPORTS" || exit 2
	rm -f -- "$REPORTS/cold-start.json" "$REPORTS/idle-rss.json" "$REPORTS/typing.json" \
		"$REPORTS/scroll.json" "$REPORTS/paint.json" "$REPORTS/open-1gb.json"
fi

ORIG_CARGO_HOME="${CARGO_HOME:-${HOME:-}/.cargo}"
ORIG_RUSTUP_HOME="${RUSTUP_HOME:-${HOME:-}/.rustup}"

if [ "$DRY" != "1" ]; then
	CARGO_HOME_DIR=$(mktemp -d "$PERF_WORK/home.cargo.XXXXXX") || exit 2
	CARGO_TMP_DIR=$(mktemp -d "$PERF_WORK/tmp.cargo.XXXXXX") || exit 2
	cleanup_run_all() {
		perf_clean_dir "$CARGO_HOME_DIR" home
		perf_clean_dir "$CARGO_TMP_DIR" tmp
	}
	trap cleanup_run_all EXIT
	cargo_envs=(
		"HOME=$CARGO_HOME_DIR"
		"TMPDIR=$CARGO_TMP_DIR"
		"PATH=$PATH"
		"CARGO_HOME=$ORIG_CARGO_HOME"
		"RUSTUP_HOME=$ORIG_RUSTUP_HOME"
		"CARGO_TARGET_DIR=$PERF_TARGET"
		"CARGO_INCREMENTAL=0"
		"NV_PERF_CACHE=$NV_PERF_CACHE"
		"CRITERION_HOME=$CRITERION_HOME"
		"CARGO_TERM_COLOR=never"
		"CARGO_NET_OFFLINE=${CARGO_NET_OFFLINE:-true}"
	)
	if [ -n "${DEVELOPER_DIR:-}" ]; then
		cargo_envs+=("DEVELOPER_DIR=$DEVELOPER_DIR")
	fi
fi

# 1. Release app build (release output in PERF_TARGET, never worktree or p7-target).
if [ "$DRY" = "1" ]; then
	printf 'HOME=%s/home.build TMPDIR=%s/tmp.build CARGO_TARGET_DIR=%s CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=${CARGO_NET_OFFLINE:-true} cargo build --release -p notvscode --features probe\n' \
		"$PERF_WORK" "$PERF_WORK" "$PERF_TARGET"
else
	env -i "${cargo_envs[@]}" cargo build --release -p notvscode --features probe || exit 1
fi

# 2. Fixtures with pruning, through run_capped (900 s deadline is build-inclusive).
FIX_OUT="$PERF_WORK/fixtures.txt"
MILLION_FILE="$NV_PERF_CACHE/million-lines.rs"
ONE_GB_FILE="$NV_PERF_CACHE/one-gb.rs"
HUNDRED_K_FILE="$NV_PERF_CACHE/lines-100000.rs"
SMALL_TYPING_FILE="$PERF_WORK/typing-small.rs"
IDLE_WS="$PERF_WORK/idle-ws"
if [ "$DRY" = "1" ]; then
	printf 'HOME=%s/home.fix TMPDIR=%s/tmp.fix CARGO_TARGET_DIR=%s NV_PERF_CACHE=%s CRITERION_HOME=%s CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=${CARGO_NET_OFFLINE:-true} run_capped 900 4096 env -i ... cargo run -p nv_perf --release --bin perf-gate -- fixtures --dir %s --prune\n' \
		"$PERF_WORK" "$PERF_WORK" "$PERF_TARGET" "$NV_PERF_CACHE" "$CRITERION_HOME" "$NV_PERF_CACHE"
else
	if ! run_capped 900 4096 env -i "${cargo_envs[@]}" \
		cargo run -p nv_perf --release --bin perf-gate -- fixtures --dir "$NV_PERF_CACHE" --prune \
		> "$FIX_OUT" 2> "$PERF_WORK/fixtures.err"; then
		echo "run-all: fixture generation failed (see $PERF_WORK/fixtures.err)" >&2
		exit 1
	fi
	MILLION_FILE=$(sed -n '1p' "$FIX_OUT")
	ONE_GB_FILE=$(sed -n '2p' "$FIX_OUT")
	HUNDRED_K_FILE=$(sed -n '3p' "$FIX_OUT")
	for f in "$MILLION_FILE" "$ONE_GB_FILE" "$HUNDRED_K_FILE"; do
		if [ -z "$f" ] || [ ! -f "$f" ]; then
			echo "run-all: fixture path missing: $f" >&2
			exit 1
		fi
	done

	# Small Rust typing sample (< 2 MiB, below the syntax cap) and idle folder with 5 files.
	prep_script='head -n 12000 "$1" > "$2" && mkdir -p "$3" && for i in 0 1 2 3 4; do sed -n "$((i * 1000 + 1)),$((i * 1000 + 1000))p" "$1" > "$3/f$i.rs"; done'
	if ! run_capped 120 1024 sh -c "$prep_script" _ "$HUNDRED_K_FILE" "$SMALL_TYPING_FILE" "$IDLE_WS"; then
		echo "run-all: small typing / idle fixture prep failed" >&2
		exit 1
	fi
fi

# 3. Criterion benches under G-02's bench cap (1800 s, 6 GB) and NV_PERF_1GB=1.
if [ "$DRY" = "1" ]; then
	printf 'HOME=%s/home.bench TMPDIR=%s/tmp.bench CARGO_TARGET_DIR=%s NV_PERF_CACHE=%s CRITERION_HOME=%s CARGO_INCREMENTAL=0 CARGO_NET_OFFLINE=${CARGO_NET_OFFLINE:-true} NV_PERF_1GB=1 run_capped 1800 6144 env -i ... cargo bench -p nv_perf\n' \
		"$PERF_WORK" "$PERF_WORK" "$PERF_TARGET" "$NV_PERF_CACHE" "$CRITERION_HOME"
	printf 'run_capped 120 1024 sh -c "head small syntax sample and write five idle files" _ %s %s %s\n' "$HUNDRED_K_FILE" "$SMALL_TYPING_FILE" "$IDLE_WS"
else
	if ! PERF_ERROR_REPORT="$PERF_WORK/bench-error.json" PERF_SCENARIO=benches \
		run_capped 1800 6144 env -i "${cargo_envs[@]}" NV_PERF_1GB=1 cargo bench -p nv_perf; then
		echo "run-all: cargo bench failed or hit its cap" >&2
		exit 1
	fi
fi

# 4. Probe scenarios (G-02 caps: typing/scroll/paint 120 s / 2 GB, open-1gb 180 s / 6 GB).
failures=0
run_probe_launch "$PROBE_BIN" typing "$REPORTS/typing.json" 120 2048 "$SMALL_TYPING_FILE" "$HUNDRED_K_FILE" "" "" "$HZ" || failures=$((failures + 1))
run_probe_launch "$PROBE_BIN" scroll "$REPORTS/scroll.json" 120 2048 "$MILLION_FILE" "" "" "" "$HZ" || failures=$((failures + 1))
# 8 px rows: 100 of them fit on a laptop's display. The cost is the rows and glyphs, not their size.
PERF_SETTINGS='{"editor.fontSize": 6, "editor.lineHeight": 8, "editor.minimap.enabled": false, "breadcrumbs.enabled": false, "workbench.statusBar.visible": false}' \
	run_probe_launch "$PROBE_BIN" paint "$REPORTS/paint.json" 120 2048 "$HUNDRED_K_FILE" "" "" "0,0,1400,2000" "$HZ" || failures=$((failures + 1))
run_probe_launch "$PROBE_BIN" open-1gb "$REPORTS/open-1gb.json" 180 6144 "$ONE_GB_FILE" "" "" "" "$HZ" || failures=$((failures + 1))

# 5. idle-rss.sh (90 s / 1 GB cap) and cold-start.sh (10 x 30 s / 1 GB caps).
if [ "$DRY" = "1" ]; then
	printf 'idle-rss.sh (HOME=%s/home.idle TMPDIR=%s/tmp.idle) run_capped 90 1024 %s\n' "$PERF_WORK" "$PERF_WORK" "$PROBE_BIN"
	printf 'cold-start.sh (HOME=%s/home.cold TMPDIR=%s/tmp.cold) run_capped 30 1024 %s 10\n' "$PERF_WORK" "$PERF_WORK" "$PROBE_BIN"
else
	OUT="$REPORTS/idle-rss.json" READY_TIMEOUT=60 IDLE_SAMPLE_SECS=2 NOTVSCODE_PROBE_FILE="$IDLE_WS" \
		bash "$SCRIPT_DIR/idle-rss.sh" "$PROBE_BIN" || failures=$((failures + 1))
	OUT="$REPORTS/cold-start.json" bash "$SCRIPT_DIR/cold-start.sh" "$PROBE_BIN" 10 || failures=$((failures + 1))
fi

# 6. Collect both sources (probe reports override criterion values for shared names), print du last.
collect_rc=0
if [ "$DRY" = "1" ]; then
	printf 'CARGO_TARGET_DIR=%s run_capped 60 1024 %s collect --criterion %s --probe %s --out %s\n' \
		"$PERF_TARGET" "$PERF_GATE_BIN" "$CRITERION_HOME" "$REPORTS" "$OUT"
else
	run_capped 60 1024 "$PERF_GATE_BIN" collect --criterion "$CRITERION_HOME" --probe "$REPORTS" --out "$OUT" || collect_rc=$?
fi

if [ "$DRY" = "1" ]; then
	printf 'du -sh %s\n' "$PERF_TARGET"
else
	du -sh "$PERF_TARGET"
fi

if [ "$collect_rc" -ne 0 ] || [ "$failures" -ne 0 ]; then
	echo "run-all: failed (collect_rc=$collect_rc, scenario failures=$failures)" >&2
	exit 3
fi
exit 0
