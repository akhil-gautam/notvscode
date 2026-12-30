#!/usr/bin/env bash
# Tests scripts/bundle.sh (plan 7E Task 7) on a prebuilt binary (pre-audit T7-08: it builds
# nothing):
#
#     scripts/test-bundle.sh [--bin PATH]     (default ${CARGO_TARGET_DIR:-target}/debug/notvscode)
#
# Prints `ok <name>` per case and exits non-zero on the first failure; `skip` off macOS. The
# bundle goes into a temp directory under $TMPDIR and is removed. It is never opened or
# registered with LaunchServices, and never copied to /Applications (pre-audit T7-10).
set -euo pipefail

if [ "$(uname -s)" != Darwin ]; then
	echo "skip test-bundle.sh (macOS only)"
	exit 0
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${CARGO_TARGET_DIR:-$ROOT/target}/debug/notvscode"
while [ $# -gt 0 ]; do
	case "$1" in
		--bin) BIN=${2:?--bin needs a path}; shift 2 ;;
		*) echo "test-bundle.sh: unknown argument $1" >&2; exit 2 ;;
	esac
done
if [ ! -x "$BIN" ]; then
	echo "test-bundle.sh: no binary at $BIN (build it first: cargo build -p notvscode)" >&2
	exit 2
fi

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
	echo "test-bundle.sh: TMPDIR must be set to an existing non-/tmp directory" >&2
	exit 2
fi
BUNDLE_OUT="$(mktemp -d "$TMP_BASE/notvscode-bundle.XXXXXX")"
trap 'rm -rf "$BUNDLE_OUT"' EXIT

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

APP="$("$ROOT/scripts/bundle.sh" --bin "$BIN" --out "$BUNDLE_OUT" --sign adhoc 2>"$BUNDLE_OUT/bundle.err")" ||
	fail bundle_builds "exit 0" "exit $? ($(cat "$BUNDLE_OUT/bundle.err"))"
expect bundle_builds "$BUNDLE_OUT/notvscode.app" "$APP"
C="$APP/Contents"

# The four paths (pre-audit T7-11: the plan said six).
missing=
for p in MacOS/notvscode Resources/bin/notvscode Resources/notvscode.icns Info.plist; do
	[ -e "$C/$p" ] || missing="$missing $p"
done
expect bundle_layout "" "$missing"
expect launcher_is_executable "yes" "$([ -x "$C/Resources/bin/notvscode" ] && echo yes || echo no)"

expect plist_lints "$C/Info.plist: OK" "$(plutil -lint "$C/Info.plist")"

VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/crates/ui/app/Cargo.toml" | head -1)"
expect plist_version_substituted "$VERSION" \
	"$(plutil -extract CFBundleShortVersionString raw -o - "$C/Info.plist")"
expect plist_has_no_placeholder "0" "$(grep -c '@[A-Z]*@' "$C/Info.plist" || true)"
BUILD_NUMBER="$(plutil -extract CFBundleVersion raw -o - "$C/Info.plist")"
expect build_number_is_numeric "yes" "$([[ $BUILD_NUMBER =~ ^[0-9]+$ ]] && echo yes || echo "no: $BUILD_NUMBER")"

# The iconset round trip lists the ten sizes.
iconutil -c iconset "$C/Resources/notvscode.icns" -o "$BUNDLE_OUT/round.iconset"
expect icns_has_all_sizes \
	"icon_128x128.png icon_128x128@2x.png icon_16x16.png icon_16x16@2x.png icon_256x256.png icon_256x256@2x.png icon_32x32.png icon_32x32@2x.png icon_512x512.png icon_512x512@2x.png" \
	"$(ls "$BUNDLE_OUT/round.iconset" | sort | tr '\n' ' ' | sed 's/ $//')"

expect codesign_verifies "0" "$(codesign --verify --deep --strict "$APP" >/dev/null 2>&1; echo $?)"

# Pre-audit T6-04: LaunchServices refuses a binary whose deployment target is newer than the
# plist claims, so the binary's minos must not exceed LSMinimumSystemVersion.
MINOS="$(vtool -show-build "$C/MacOS/notvscode" | awk '$1 == "minos" { print $2; exit }')"
PLIST_MIN="$(plutil -extract LSMinimumSystemVersion raw -o - "$C/Info.plist")"
covers() {
	# $1 <= $2, as major.minor[.patch]
	awk -v a="$1" -v b="$2" 'BEGIN {
		split(a, x, "."); split(b, y, ".")
		for (i = 1; i <= 3; i++) { if (x[i] + 0 < y[i] + 0) exit 0; if (x[i] + 0 > y[i] + 0) exit 1 }
		exit 0 }'
}
expect minimum_system_version_covers_the_binary "yes" \
	"$(covers "$MINOS" "$PLIST_MIN" && echo yes || echo "no: minos $MINOS > $PLIST_MIN")"

# A direct exec under a temp HOME (pre-audit T7-10); `--version` touches nothing (T5-08).
VHOME="$BUNDLE_OUT/home"
mkdir -p "$VHOME"
expect executable_runs_version "$VERSION" \
	"$(HOME="$VHOME" "$C/MacOS/notvscode" --version < /dev/null | head -1)"
expect version_writes_nothing "" "$(cd "$VHOME" && find . -mindepth 1)"

# The bundled exec shim runs its spec's command with exact output and no CLI warning, under
# the isolated HOME and TMPDIR, bounded by a watchdog that kills only that child pid (m-c).
SPEC_DIR="$BUNDLE_OUT/mcp-specs"
mkdir -p "$SPEC_DIR" "$BUNDLE_OUT/tmp"
SPEC="$SPEC_DIR/spec.json"
printf '%s' '{"command":"/usr/bin/printenv","args":["BUNDLE_SHIM"],"env":{"BUNDLE_SHIM":"bundled-shim-payload"}}' > "$SPEC"
set +e
env -i PATH=/usr/bin:/bin HOME="$VHOME" TMPDIR="$BUNDLE_OUT/tmp" \
	"$C/MacOS/notvscode" --exec-mcp-server "$SPEC" \
	>"$BUNDLE_OUT/shim.out" 2>"$BUNDLE_OUT/shim.err" < /dev/null &
SHIM_PID=$!
( sleep 10; kill -KILL "$SHIM_PID" 2>/dev/null || true ) &
WATCHDOG_PID=$!
wait "$SHIM_PID"
SHIM_CODE=$?
kill "$WATCHDOG_PID" 2>/dev/null || true
wait "$WATCHDOG_PID" 2>/dev/null || true
set -e
expect bundled_shim_exits_0 "0" "$SHIM_CODE"
printf 'bundled-shim-payload\n' > "$BUNDLE_OUT/shim.want"
expect bundled_shim_printenv "0" "$(cmp -s "$BUNDLE_OUT/shim.want" "$BUNDLE_OUT/shim.out"; echo $?)"
expect bundled_shim_stderr_empty "" "$(cat "$BUNDLE_OUT/shim.err")"
expect bundled_shim_home_untouched "" "$(cd "$VHOME" && find . -mindepth 1)"

# The bundled launcher finds its app.
expect bundled_launcher_finds_the_app "spawn $(cd -P "$C/MacOS" && pwd)/notvscode a.rs" \
	"$(NOTVSCODE_LAUNCHER_DRY_RUN=1 "$C/Resources/bin/notvscode" a.rs < /dev/null)"

# Pre-audit T7-06: `debug` means cargo's `dev` profile, whose output is `<target>/debug`; with
# `--no-build` the binary comes from CARGO_TARGET_DIR. Nothing is built.
FAKE_TARGET="$BUNDLE_OUT/fake-target"
mkdir -p "$FAKE_TARGET/debug" "$BUNDLE_OUT/dbg"
printf '#!/bin/sh\necho fake\n' > "$FAKE_TARGET/debug/notvscode"
chmod 755 "$FAKE_TARGET/debug/notvscode"
DBG_APP="$(CARGO_TARGET_DIR="$FAKE_TARGET" "$ROOT/scripts/bundle.sh" --profile debug --no-build \
	--sign none --out "$BUNDLE_OUT/dbg" 2>/dev/null)" || fail debug_profile_means_dev "exit 0" "exit $?"
expect debug_profile_means_dev "fake" "$("$DBG_APP/Contents/MacOS/notvscode")"
set +e
"$ROOT/scripts/bundle.sh" --profile bogus --no-build --out "$BUNDLE_OUT/dbg" >/dev/null 2>&1
CODE=$?
set -e
expect an_unknown_profile_is_refused "2" "$CODE"
