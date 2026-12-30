#!/usr/bin/env bash
# Fake-binary tests for scripts/perf (plan 7E Task 24, audit G-01..G-04, R1, R4).
# Never runs cargo, notvscode, or any agent CLI: every app, bench and ps it runs is fake.
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
PERF="$ROOT/scripts/perf"

check_non_tmp_dir() {
	local _tmp_lower
	_tmp_lower="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')"
	case "$_tmp_lower/" in
		/|/tmp/*|/private/tmp/*|/system/volumes/data/tmp/*|/system/volumes/data/private/tmp/*)
			return 1
			;;
	esac
	return 0
}

TMP_BASE="${TMPDIR:-$(getconf DARWIN_USER_TEMP_DIR 2>/dev/null || true)}"
mkdir -p "$TMP_BASE" 2>/dev/null || true
if [ -z "$TMP_BASE" ] || ! check_non_tmp_dir "$TMP_BASE"; then
	echo "test-perf-scripts: TMPDIR must be set to an existing non-/tmp directory" >&2
	exit 2
fi
X="$(mktemp -d "$TMP_BASE/perf-scripts-test.XXXXXX")" || exit 2
X="$(cd -P "$X" && pwd)"
mkdir -p "$X/fakebin" "$X/state" "$X/fake-home"

ORIG_PATH="$PATH"
export PATH="$X/fakebin:$ORIG_PATH"
export HOME="$X/fake-home"
unset PERF_WORK PERF_TARGET NOTVSCODE_PROBE NOTVSCODE_PROBE_OUT LEAK_CHECK_VAR

PIDS_FILE="$X/started-pids"
: > "$PIDS_FILE"
note_pid() { printf '%s\n' "$1" >> "$PIDS_FILE"; }

cleanup() {
	local p
	for p in $(cat "$PIDS_FILE" 2>/dev/null); do
		case "$p" in ''|*[!0-9]*) continue ;; esac
		[ "$p" -le 1 ] && continue
		if kill -0 "$p" 2>/dev/null; then
			kill -KILL "$p" 2>/dev/null || true
		fi
	done
	rm -rf -- "$X"
}
trap cleanup EXIT INT TERM

# Fake `ps`: watchdog calls (PERF_WATCHDOG_PS=1) report from group_rss.txt or 4096 KB.
# Single-pid calls (idle-rss) consume sample_seq.txt via sample_idx.txt.
cat > "$X/fakebin/ps" <<EOF
#!/usr/bin/env bash
state="$X/state"
pids=""
prev=""
for a in "\$@"; do
	if [ "\$prev" = "-p" ]; then pids="\$a"; fi
	prev="\$a"
done
if [ "\${PERF_WATCHDOG_PS:-}" = "1" ]; then
	if [ -f "\$state/group_rss.txt" ]; then
		cat "\$state/group_rss.txt"
	else
		echo 4096
	fi
	exit 0
fi
if [ -f "\$state/sample_seq.txt" ]; then
	n=0
	[ -f "\$state/sample_idx.txt" ] && n=\$(cat "\$state/sample_idx.txt")
	lines=\$(wc -l < "\$state/sample_seq.txt" | tr -d ' ')
	target=\$((n + 1))
	[ "\$target" -gt "\$lines" ] && target="\$lines"
	sed -n "\${target}p" "\$state/sample_seq.txt"
	echo \$((n + 1)) > "\$state/sample_idx.txt"
	exit 0
fi
echo 1024
EOF
chmod +x "$X/fakebin/ps"

# Fake `ioreg`: the screen is locked only while state/locked exists.
cat > "$X/fakebin/ioreg" <<EOF
#!/usr/bin/env bash
[ -f "$X/state/locked" ] && echo '"IOConsoleUsers" = ({"CGSSessionScreenIsLocked"=Yes})'
exit 0
EOF
chmod +x "$X/fakebin/ioreg"
export PERF_IOREG="$X/fakebin/ioreg"

reset_fake_ps() {
	rm -f "$X/state/group_rss.txt" "$X/state/sample_seq.txt" "$X/state/sample_idx.txt"
}

# Fake app binary factory. $1 = path, $2 = mode, $3 = optional script body (mode "custom").
make_app() {
	local path=$1 mode=$2 body=${3:-}
	case "$mode" in
		sequence)
			cat > "$path" <<EOF
#!/usr/bin/env bash
set -eu
[ "\${LEAK_CHECK_VAR:-}" = "" ] || exit 40
[ "\$NOTVSCODE_BACKGROUND" = "1" ] || exit 41
[ "\$PATH" = "/usr/bin:/bin:/usr/sbin:/sbin" ] || exit 42
case "\$HOME" in $X/*) ;; *) exit 43 ;; esac
case "\$TMPDIR" in $X/*) ;; *) exit 44 ;; esac
[ "\$HOME" != "\$TMPDIR" ] || exit 45
[ -d "\$HOME" ] && [ -d "\$TMPDIR" ] || exit 46
idx=0
[ -f "$X/state/cold_idx" ] && idx=\$(cat "$X/state/cold_idx")
vals=($body)
v=\${vals[\$idx]}
echo \$((idx + 1)) > "$X/state/cold_idx"
printf '{"scenario":"cold-start","metrics":{"cold_start_ms":{"value":%s,"unit":"ms"}}}\n' "\$v" > "\$NOTVSCODE_PROBE_OUT"
printf '%s\n' "\$HOME" >> "$X/state/cold_homes"
printf '%s\n' "\$TMPDIR" >> "$X/state/cold_tmps"
EOF
			;;
		idle-ready)
			cat > "$path" <<EOF
#!/usr/bin/env bash
set -eu
printf '%s\n' "\$HOME" > "$X/state/idle_home"
printf '%s\n' "\$TMPDIR" > "$X/state/idle_tmp"
[ "\$NOTVSCODE_BACKGROUND" = "1" ] || exit 48
[ "\$PATH" = "/usr/bin:/bin:/usr/sbin:/sbin" ] || exit 47
sleep 0.2
printf 'ready\n' > "\$NOTVSCODE_PROBE_READY"
exec /bin/sleep 30
EOF
			;;
		idle-never) cat > "$path" <<'EOF'
#!/usr/bin/env bash
exec /bin/sleep 30
EOF
			;;
		no-report) cat > "$path" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
			;;
		custom) printf '%s\n' "$body" > "$path" ;;
	esac
	chmod +x "$path"
}

json_get() {
	python3 -c 'import json,sys
d=json.load(open(sys.argv[1]))
v=d
for k in sys.argv[2:]:
    v=v[k] if not k.isdigit() else v[int(k)]
print(v)' "$@"
}

PASS=0
FAIL=0
run_case() {
	local name=$1
	shift
	if ( set -e; "$@" ); then
		echo "ok $name"
		PASS=$((PASS + 1))
	else
		echo "FAIL $name"
		FAIL=$((FAIL + 1))
	fi
}

t_cap() {
	reset_fake_ps
	printf '400000\n400000\n400000\n' > "$X/state/group_rss.txt"
	printf '#!/usr/bin/env bash\nexec /bin/sleep 20\n' > "$X/fakecap.sh"
	chmod +x "$X/fakecap.sh"
	local rc=0
	PERF_ERROR_REPORT="$X/state/cap-report.json" run_capped 20 1000 "$X/fakecap.sh" >/dev/null 2>&1 || rc=$?
	[ "$rc" -eq 137 ] || { echo "expected 137 got $rc" >&2; return 1; }
	[ -s "$X/state/cap-report.json" ] || return 1
	[ -n "$(json_get "$X/state/cap-report.json" error)" ] || return 1
}

t_deadline() {
	reset_fake_ps
	printf '#!/usr/bin/env bash\nexec /bin/sleep 20\n' > "$X/fakedl.sh"
	chmod +x "$X/fakedl.sh"
	local rc=0
	PERF_ERROR_REPORT="$X/state/dl-report.json" run_capped 1 2048 "$X/fakedl.sh" >/dev/null 2>&1 || rc=$?
	[ "$rc" -eq 124 ] || { echo "expected 124 got $rc" >&2; return 1; }
	[ -n "$(json_get "$X/state/dl-report.json" error)" ] || return 1
}

t_grandchild() {
	reset_fake_ps
	rm -f "$X/state/grandchild.pid" "$X/state/parent.pid"
	cat > "$X/tree-parent.sh" <<EOF
#!/usr/bin/env bash
trap '' TERM
bash -c 'trap "" TERM; exec /bin/sleep 30' &
echo \$! > $X/state/grandchild.pid
echo \$\$ > $X/state/parent.pid
while :; do sleep 1; done
EOF
	chmod +x "$X/tree-parent.sh"
	/bin/sleep 20 &
	local decoy=$!
	note_pid "$decoy"
	local rc=0
	PERF_ERROR_REPORT="$X/state/gc-report.json" RUN_CAPPED_KILL_GRACE=0.2 \
		run_capped 1 1024 "$X/tree-parent.sh" >/dev/null 2>&1 || rc=$?
	local parent child p bad=0
	parent=$(cat "$X/state/parent.pid" 2>/dev/null || true)
	child=$(cat "$X/state/grandchild.pid" 2>/dev/null || true)
	[ "$rc" -eq 124 ] || { echo "expected 124 got $rc" >&2; bad=1; }
	for p in "$parent" "$child"; do
		case "$p" in ''|*[!0-9]*) bad=1; continue ;; esac
		note_pid "$p"
		local alive=0
		for _ in $(seq 1 20); do
			if ! kill -0 "$p" 2>/dev/null; then alive=1; break; fi
			sleep 0.1
		done
		[ "$alive" -eq 1 ] || { echo "pid $p still alive" >&2; bad=1; }
	done
	kill -0 "$decoy" 2>/dev/null || { echo "decoy process was killed!" >&2; bad=1; }
	# Always clean up leftover test processes by numeric pid before returning.
	for p in "$parent" "$child" "$decoy"; do
		case "$p" in ''|*[!0-9]*) continue ;; esac
		[ "$p" -gt 1 ] && kill -KILL "$p" 2>/dev/null || true
	done
	return "$bad"
}

t_normal_exit_passthrough() {
	reset_fake_ps
	printf '#!/usr/bin/env bash\nexit 7\n' > "$X/exit7.sh"
	chmod +x "$X/exit7.sh"
	local rc=0
	rm -f "$X/state/normal-report.json"
	PERF_ERROR_REPORT="$X/state/normal-report.json" run_capped 5 1024 "$X/exit7.sh" || rc=$?
	[ "$rc" -eq 7 ] && [ ! -e "$X/state/normal-report.json" ]
}

t_cold_odd() {
	reset_fake_ps
	make_app "$X/cold-odd" sequence "10 30 20"
	local out="$X/cold-odd.json"
	LEAK_CHECK_VAR=secret PERF_WORK="$X/work-odd" OUT="$out" \
		bash "$PERF/cold-start.sh" "$X/cold-odd" 3 >"$X/state/cold-odd.log" 2>&1 || return 1
	[ "$(json_get "$out" metrics cold_start_ms value)" = "20.0" ] || { echo "bad median: $(cat "$out")" >&2; return 1; }
	local h t
	while read -r h; do [ ! -e "$h" ] || { echo "home not deleted: $h" >&2; return 1; }; done < "$X/state/cold_homes"
	while read -r t; do [ ! -e "$t" ] || { echo "tmp not deleted: $t" >&2; return 1; }; done < "$X/state/cold_tmps"
	[ -d "$X/work-odd" ] || return 1
}

t_cold_even() {
	reset_fake_ps
	rm -f "$X/state/cold_idx" "$X/state/cold_homes" "$X/state/cold_tmps"
	make_app "$X/cold-even" sequence "10 40 20 30"
	local out="$X/cold-even.json"
	PERF_WORK="$X/work-even" OUT="$out" bash "$PERF/cold-start.sh" "$X/cold-even" 4 >/dev/null 2>&1 || return 1
	[ "$(json_get "$out" metrics cold_start_ms value)" = "25.0" ] || { echo "bad even median: $(cat "$out")" >&2; return 1; }
}

t_missing_report() {
	reset_fake_ps
	make_app "$X/norep" no-report
	local out="$X/missing.json"
	local rc=0
	PERF_WORK="$X/work-missing" OUT="$out" bash "$PERF/cold-start.sh" "$X/norep" 2 >/dev/null 2>&1 || rc=$?
	[ "$rc" -eq 3 ] || { echo "expected exit 3 got $rc" >&2; return 1; }
	[ -n "$(json_get "$out" error)" ] || return 1
}

t_locked_screen() {
	reset_fake_ps
	rm -f "$X/state/cold_idx" "$X/state/cold_homes"
	make_app "$X/never" sequence "10"
	touch "$X/state/locked"
	local out="$X/locked.json" rc=0
	PERF_WORK="$X/work-locked" OUT="$out" bash "$PERF/cold-start.sh" "$X/never" 1 >/dev/null 2>&1 || rc=$?
	rm -f "$X/state/locked"
	[ "$rc" -eq 3 ] || { echo "expected exit 3 got $rc" >&2; return 1; }
	case "$(json_get "$out" error)" in "the screen is locked"*) ;; *) return 1 ;; esac
	[ ! -e "$X/state/cold_homes" ] || { echo "the app was launched" >&2; return 1; }
}

t_idle_max() {
	reset_fake_ps
	make_app "$X/idle-ok" idle-ready
	printf '150000\n153600\n151000\n' > "$X/state/sample_seq.txt"
	local out="$X/idle-max.json"
	local rc=0
	PERF_WORK="$X/work-idle" OUT="$out" READY_TIMEOUT=5 IDLE_SAMPLE_SECS=0.05 \
		bash "$PERF/idle-rss.sh" "$X/idle-ok" >"$X/state/idle-max.log" 2>&1 || rc=$?
	[ "$rc" -eq 0 ] || { cat "$X/state/idle-max.log" >&2; return 1; }
	local v
	v=$(python3 -c 'import json,sys; print(round(json.load(open(sys.argv[1]))["metrics"]["idle_rss_mb"]["value"], 4))' "$out")
	[ "$v" = "150.0" ] || { echo "got idle_rss_mb=$v" >&2; return 1; }
	[ "$(json_get "$out" metrics idle_rss_mb unit)" = "MB" ] || return 1
	local h t
	h=$(cat "$X/state/idle_home"); t=$(cat "$X/state/idle_tmp")
	[ ! -e "$h" ] && [ ! -e "$t" ]
}

t_idle_timeout() {
	reset_fake_ps
	make_app "$X/idle-never" idle-never
	local out="$X/idle-timeout.json"
	local rc=0
	PERF_WORK="$X/work-idle-to" OUT="$out" READY_TIMEOUT=1 IDLE_SAMPLE_SECS=0.05 \
		bash "$PERF/idle-rss.sh" "$X/idle-never" >/dev/null 2>&1 || rc=$?
	[ "$rc" -eq 3 ] || { echo "expected exit 3 got $rc" >&2; return 1; }
	[ -n "$(json_get "$out" error)" ] || return 1
}

t_refusals() {
	local script bad
	for script in cold-start.sh idle-rss.sh run-all.sh; do
		rc=0
		bash "$PERF/$script" >/dev/null 2>&1 || rc=$?
		[ "$rc" -eq 2 ] || { echo "$script unset PERF_WORK rc=$rc" >&2; return 1; }
		rc=0
		PERF_WORK="" bash "$PERF/$script" >/dev/null 2>&1 || rc=$?
		[ "$rc" -eq 2 ] || { echo "$script empty PERF_WORK rc=$rc" >&2; return 1; }
		rc=0
		PERF_WORK="/" bash "$PERF/$script" >/dev/null 2>&1 || rc=$?
		[ "$rc" -eq 2 ] || { echo "$script / PERF_WORK rc=$rc" >&2; return 1; }
		rc=0
		PERF_WORK="$HOME" bash "$PERF/$script" >/dev/null 2>&1 || rc=$?
		[ "$rc" -eq 2 ] || { echo "$script HOME PERF_WORK rc=$rc" >&2; return 1; }
	done
	# Symlink to HOME must also be refused, and caller's directories never deleted.
	mkdir -p "$X/keep-dir"
	ln -s "$HOME" "$X/home-link"
	rc=0
	PERF_WORK="$X/home-link" bash "$PERF/cold-start.sh" /bin/true 1 >/dev/null 2>&1 || rc=$?
	[ "$rc" -eq 2 ] || return 1
	[ -d "$X/keep-dir" ] || return 1
	local pw="$X/work-valid"
	mkdir -p "$pw"
	local rc=0
	PERF_WORK="$pw" PERF_TARGET="$ROOT/p7-target" DRY_RUN=1 bash "$PERF/run-all.sh" >/dev/null 2>&1 || rc=$?
	[ "$rc" -eq 2 ] || { echo "p7-target PERF_TARGET rc=$rc" >&2; return 1; }
	rc=0
	PERF_WORK="$pw" PERF_TARGET="$ROOT/release-out" DRY_RUN=1 bash "$PERF/run-all.sh" >/dev/null 2>&1 || rc=$?
	[ "$rc" -eq 2 ] || { echo "worktree PERF_TARGET rc=$rc" >&2; return 1; }
}

t_dry_run() {
	local dry="$X/dry-work" dt="$X/dry-target"
	mkdir -p "$X/fakecargo" "$dry"
	cat > "$X/fakecargo/cargo" <<EOF
#!/usr/bin/env bash
echo "CARGO-RAN \$*" >> "$X/state/cargo-calls.txt"
exit 99
EOF
	chmod +x "$X/fakecargo/cargo"
	rm -f "$X/state/cargo-calls.txt"
	local out rc=0
	out=$(DRY_RUN=1 PERF_WORK="$dry" PERF_TARGET="$dt" PATH="$X/fakecargo:$PATH" \
		bash "$PERF/run-all.sh" 2>&1) || rc=$?
	[ "$rc" -eq 0 ] || { echo "dry run rc=$rc: $out" >&2; return 1; }
	[ ! -e "$X/state/cargo-calls.txt" ] || { echo "cargo actually ran in DRY_RUN" >&2; return 1; }
	printf '%s\n' "$out" > "$X/state/dry.txt"
	python3 - "$X/state/dry.txt" <<'PY'
import sys
text = open(sys.argv[1]).read()
need = ["HOME=", "TMPDIR=", "NV_PERF_CACHE", "CARGO_TARGET_DIR", "CRITERION_HOME", "CARGO_INCREMENTAL=0", "--prune",
        "run_capped 30 1024", "run_capped 120 2048", "run_capped 180 6144", "run_capped 90 1024", "run_capped 1800 6144",
        "collect", "du "]
missing = [n for n in need if n not in text]
assert not missing, f"missing {missing} in dry run:\n{text}"
assert "CARGO-RAN" not in text
order = ["build --release", "fixtures --dir", "cargo bench", "NOTVSCODE_PROBE=typing", "NOTVSCODE_PROBE=scroll", "NOTVSCODE_PROBE=paint", "NOTVSCODE_PROBE=open-1gb", "idle-rss.sh", "cold-start.sh", "collect --criterion"]
pos = []
for name in order:
    i = text.find(name)
    assert i >= 0, f"{name} absent"
    pos.append(i)
assert pos == sorted(pos), f"order wrong {pos} in:\n{text}"
assert text.strip().splitlines()[-1].startswith("du -sh "), text.splitlines()[-1]
PY
}

source "$PERF/lib.sh" 2>/dev/null || true
run_case "run_capped_rss_cap_sums_descendants_and_kills" t_cap
run_case "run_capped_deadline_exits_124_and_writes_error" t_deadline
run_case "run_capped_kills_term_ignoring_grandchild_only_by_pid" t_grandchild
run_case "run_capped_passes_through_normal_exit" t_normal_exit_passthrough
run_case "cold_start_median_of_odd" t_cold_odd
run_case "cold_start_median_of_even" t_cold_even
run_case "cold_start_missing_report_is_error" t_missing_report
run_case "a_locked_screen_is_an_error_and_launches_nothing" t_locked_screen
run_case "idle_rss_takes_the_max_and_converts" t_idle_max
run_case "idle_rss_times_out_when_never_ready" t_idle_timeout
run_case "scripts_refuse_bad_perf_work" t_refusals
run_case "run_all_dry_run_lists_the_steps" t_dry_run

echo "passed $PASS failed $FAIL"
[ "$FAIL" -eq 0 ]
