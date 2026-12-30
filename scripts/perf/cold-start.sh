#!/usr/bin/env bash
# Median cold_start_ms over <n=10> isolated cold-start probe launches (Task 24, G-02).
# Writes probe-format JSON to $OUT, or stdout when OUT is unset.
set -uo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=lib.sh
source "$SCRIPT_DIR/lib.sh"

require_perf_work

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
	echo "usage: cold-start.sh <app-or-binary> <n=10>" >&2
	exit 2
fi
BIN="$(resolve_binary "$1")" || exit 2
N="${2:-10}"
case "$N" in ''|0|*[!0-9]*) echo "cold-start.sh: bad n $N" >&2; exit 2 ;; esac
if [ ! -x "$BIN" ]; then
	echo "cold-start.sh: binary not executable: $BIN" >&2
	exit 2
fi

OUT_TARGET="${OUT:-}"

if [ "${DRY_RUN:-0}" = "1" ]; then
	for ((i = 1; i <= N; i++)); do
		printf 'run_capped 30 1024 env -i HOME=%s/home.cold.%s TMPDIR=%s/tmp.cold.%s PATH=%s NOTVSCODE_BACKGROUND=1 NOTVSCODE_PROBE=cold-start NOTVSCODE_PROBE_OUT=%s %s\n' \
			"$PERF_WORK" "$i" "$PERF_WORK" "$i" "$PERF_MINIMAL_PATH" "$PERF_WORK/cold-start-$i.json" "$BIN"
	done
	exit 0
fi

COLD_WORK=$(mktemp -d "$PERF_WORK/cold-start.XXXXXX") || exit 3
trap 'perf_clean_dir "$COLD_WORK" cold-start' EXIT

for ((i = 1; i <= N; i++)); do
	r="$COLD_WORK/$i.json"
	if ! run_probe_launch "$BIN" cold-start "$r" 30 1024 "" "" "" "" > "$COLD_WORK/$i.log" 2>&1; then
		msg="cold-start launch $i failed"
		if [ -s "$r" ]; then
			m=$(perf_py -c 'import json,sys; print(json.load(open(sys.argv[1])).get("error") or "")' "$r" 2>/dev/null || true)
			[ -n "$m" ] && msg="$m"
		fi
		perf_write_error "$OUT_TARGET" cold-start "$msg"
		exit 3
	fi
	if ! perf_py -c 'import json,sys; m=json.load(open(sys.argv[1]))["metrics"]["cold_start_ms"]; assert isinstance(m["value"], (int,float)) and m["unit"]=="ms"' "$r" 2>/dev/null; then
		perf_write_error "$OUT_TARGET" cold-start "run $i missing cold_start_ms"
		exit 3
	fi
done

perf_py - "$OUT_TARGET" "$N" "$COLD_WORK" <<'PY'
import json, os, sys
out, n, work = sys.argv[1], int(sys.argv[2]), sys.argv[3]
vals = []
for i in range(1, n + 1):
    with open(os.path.join(work, f"{i}.json"), encoding="utf-8") as f:
        vals.append(float(json.load(f)["metrics"]["cold_start_ms"]["value"]))
vals.sort()
mid = n // 2
median = vals[mid] if n % 2 == 1 else (vals[mid - 1] + vals[mid]) / 2.0
text = json.dumps({"scenario": "cold-start", "metrics": {"cold_start_ms": {"value": median, "unit": "ms"}}}, separators=(",", ":")) + "\n"
if out:
    os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
    with open(out, "w", encoding="utf-8") as f:
        f.write(text)
else:
    sys.stdout.write(text)
PY
