#!/usr/bin/env bash
# Tests packaging/macos/bin/notvscode (plan 7E Task 7) on a fake bundle in a temp directory:
# prints `ok <name>` per case and exits non-zero on the first failure. Never starts the app:
# the fake binary is a script that echoes its arguments, and most cases are dry runs.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LAUNCHER="$ROOT/packaging/macos/bin/notvscode"
check_non_tmp_dir() {
	_tmp_lower="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')"
	case "$_tmp_lower/" in
		/|/tmp/*|/private/tmp/*|/system/volumes/data/tmp/*|/system/volumes/data/private/tmp/*)
			return 1
			;;
	esac
	return 0
}
TMP_BASE="${TMPDIR:-$(getconf DARWIN_USER_TEMP_DIR 2>/dev/null || true)}"
if [ -n "$TMP_BASE" ]; then
	TMP_BASE="$(cd -P -- "$TMP_BASE" 2>/dev/null && /bin/pwd -P || true)"
fi
if ! check_non_tmp_dir "$TMP_BASE"; then
	echo "test-launcher.sh: TMPDIR must be set to an existing non-/tmp directory" >&2
	exit 2
fi
X="$(mktemp -d "$TMP_BASE/notvscode-launcher.XXXXXX")"
trap 'rm -rf "$X"' EXIT
# The physical path: `cd -P` in the launcher resolves /var to /private/var.
X="$(cd -P "$X" && pwd)"

APP="$X/notvscode.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/bin" "$X/mid" "$X/usr/local/bin" "$X/plain"
cat > "$APP/Contents/MacOS/notvscode" <<'EOF'
#!/usr/bin/env bash
printf 'ran'
printf ' [%s]' "$@"
printf '\n'
exit "${FAKE_EXIT:-0}"
EOF
chmod 755 "$APP/Contents/MacOS/notvscode"
cp "$LAUNCHER" "$APP/Contents/Resources/bin/notvscode"
chmod 755 "$APP/Contents/Resources/bin/notvscode"
# Two hops, the second relative to the link's directory.
ln -s ../notvscode.app/Contents/Resources/bin/notvscode "$X/mid/notvscode"
ln -s "$X/mid/notvscode" "$X/usr/local/bin/notvscode"
LINK="$X/usr/local/bin/notvscode"
BIN="$APP/Contents/MacOS/notvscode"

fail() {
	echo "FAIL $1"
	echo "  expected: $2"
	echo "  actual:   $3"
	exit 1
}

expect() {
	local name=$1 want=$2 got=$3
	[ "$got" = "$want" ] || fail "$name" "$want" "$got"
	echo "ok $name"
}

dry() {
	NOTVSCODE_LAUNCHER_DRY_RUN=1 "$LINK" "$@" < /dev/null
}

expect resolves_a_two_hop_symlink_chain "spawn $BIN a.rs" "$(dry a.rs)"
expect wait_runs_in_the_foreground "exec $BIN --wait a.rs" "$(dry --wait a.rs)"
expect version_runs_in_the_foreground "exec $BIN --version" "$(dry --version)"
expect help_runs_in_the_foreground "exec $BIN -h" "$(dry -h)"
expect a_wait_cluster_runs_in_the_foreground "exec $BIN -nw a.rs" "$(dry -nw a.rs)"
expect options_after_a_double_dash_are_paths "spawn $BIN -- -w" "$(dry -- -w)"
expect spaces_in_paths_survive "spawn $BIN my\\ file.rs" "$(dry "my file.rs")"

# The real foreground run: the fake binary sees each argument whole.
expect foreground_passes_the_arguments_whole "ran [-w] [my file.rs]" "$("$LINK" -w "my file.rs" < /dev/null)"

# A lone `-` with piped stdin becomes a temp file under TMPDIR (pre-audit T7-05).
STDIN_TMP="$X/stdin-tmp"
mkdir -p "$STDIN_TMP"
OUT="$(printf 'piped\n' | TMPDIR="$STDIN_TMP" NOTVSCODE_LAUNCHER_DRY_RUN=1 "$LINK" - a.rs)"
STDIN_FILE="$(ls "$STDIN_TMP"/code-stdin-* 2>/dev/null || true)"
[ -n "$STDIN_FILE" ] || fail stdin_dash_becomes_a_temp_file "a code-stdin-XXX file" "none"
expect stdin_dash_becomes_a_temp_file \
	"Reading from stdin via: $STDIN_FILE
spawn $BIN $STDIN_FILE a.rs" "$OUT"
expect stdin_file_holds_the_input "piped" "$(cat "$STDIN_FILE")"

# M-5: with -w (foreground), the launcher removes its stdin temp file after the binary exits
# (both on success and on failure).
WAIT_STDIN_TMP="$X/wait-stdin-tmp"
mkdir -p "$WAIT_STDIN_TMP"
printf 'piped\n' | TMPDIR="$WAIT_STDIN_TMP" "$LINK" -w - >/dev/null
expect stdin_file_removed_after_wait "" "$(ls "$WAIT_STDIN_TMP"/code-stdin-* 2>/dev/null || true)"
set +e
printf 'piped\n' | TMPDIR="$WAIT_STDIN_TMP" FAKE_EXIT=7 "$LINK" -w - >/dev/null
WAIT_FAIL_CODE=$?
set -e
expect wait_failure_preserves_exit_code "7" "$WAIT_FAIL_CODE"
expect stdin_file_removed_after_wait_failure "" "$(ls "$WAIT_STDIN_TMP"/code-stdin-* 2>/dev/null || true)"

# Not inside a .app: exit 1 and the message on stderr (pre-audit T7-02, T7-07: never /tmp).
cp "$LAUNCHER" "$X/plain/notvscode"
chmod 755 "$X/plain/notvscode"
set +e
ERR="$("$X/plain/notvscode" a.rs 2>&1 >/dev/null)"
CODE=$?
STDOUT="$("$X/plain/notvscode" a.rs 2>/dev/null)"
set -e
expect not_in_an_app_bundle_fails \
	"1 Unable to determine app path from symlink : $X/plain/notvscode |" "$CODE $ERR |$STDOUT"
