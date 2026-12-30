#!/usr/bin/env bash
# Builds notvscode.app (plan 7E Task 7):
#
#     scripts/bundle.sh [--out DIR] [--profile release|dev] [--no-build] [--bin PATH]
#                       [--sign adhoc|none]
#
# - `--out` (default `target/bundle`) receives `notvscode.app`; nothing else is written.
# - `--profile` is cargo's: `release` (default) or `dev` (`debug` means `dev`: cargo reserves
#   the name, pre-audit T7-06). The binary is `${CARGO_TARGET_DIR:-target}/<release|debug>`.
# - `--no-build` skips cargo; `--bin PATH` takes that prebuilt binary (and implies it).
# - `--sign adhoc` (default) signs with `codesign --sign -` (no keychain); `none` does not.
#
# It never touches /Applications or the home directory, never opens or registers the bundle.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/target/bundle"
PROFILE=release
BUILD=1
BIN=
SIGN=adhoc

usage() {
	sed -n '2,13p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2
	exit 2
}

while [ $# -gt 0 ]; do
	case "$1" in
		--out) OUT=${2:?--out needs a directory}; shift 2 ;;
		--profile) PROFILE=${2:?--profile needs a name}; shift 2 ;;
		--no-build) BUILD=; shift ;;
		--bin) BIN=${2:?--bin needs a path}; BUILD=; shift 2 ;;
		--sign) SIGN=${2:?--sign needs adhoc or none}; shift 2 ;;
		-h|--help) usage ;;
		*) echo "bundle.sh: unknown argument $1" >&2; usage ;;
	esac
done

case "$PROFILE" in
	release) PROFILE_DIR=release ;;
	dev|debug) PROFILE=dev; PROFILE_DIR=debug ;;
	*) echo "bundle.sh: --profile is release or dev" >&2; exit 2 ;;
esac
case "$SIGN" in
	adhoc|none) ;;
	*) echo "bundle.sh: --sign is adhoc or none" >&2; exit 2 ;;
esac

COMMIT="$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || true)"
if [ -n "$BUILD" ]; then
	(cd "$ROOT" && NOTVSCODE_COMMIT="$COMMIT" cargo build --profile "$PROFILE" -p notvscode)
fi
if [ -z "$BIN" ]; then
	TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
	BIN="$TARGET_DIR/$PROFILE_DIR/notvscode"
fi
if [ ! -x "$BIN" ]; then
	echo "bundle.sh: no binary at $BIN" >&2
	exit 1
fi

# The package version (`version = "x.y.z"` in the app crate's [package]).
VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/crates/ui/app/Cargo.toml" | head -1)"
if [ -z "$VERSION" ]; then
	echo "bundle.sh: no version in crates/ui/app/Cargo.toml" >&2
	exit 1
fi
# The build number: the commit count, or the UTC date in a shallow or git-less checkout, where
# the count means nothing (pre-audit T7-09).
if [ "$(git -C "$ROOT" rev-parse --is-shallow-repository 2>/dev/null || echo none)" = false ]; then
	BUILD_NUMBER="$(git -C "$ROOT" rev-list --count HEAD)"
else
	BUILD_NUMBER="$(date -u +%Y%m%d)"
fi

APP="$OUT/notvscode.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/bin"
cp "$BIN" "$APP/Contents/MacOS/notvscode"
chmod 755 "$APP/Contents/MacOS/notvscode"
cp "$ROOT/packaging/macos/bin/notvscode" "$APP/Contents/Resources/bin/notvscode"
chmod 755 "$APP/Contents/Resources/bin/notvscode"
sed -e "s/@VERSION@/$VERSION/g" -e "s/@BUILD@/$BUILD_NUMBER/g" \
	"$ROOT/packaging/macos/Info.plist" > "$APP/Contents/Info.plist"

# The icon: the ten iconset sizes from the committed 1024 PNG; 16 and 32 px have their own
# simpler drawings.
ICONSET="$(mktemp -d "$OUT/notvscode.XXXXXX")"
trap 'rm -rf "$ICONSET"' EXIT
ICONSET_DIR="$ICONSET/notvscode.iconset"
mkdir -p "$ICONSET_DIR"
icon_png() { # PIXELS NAME
	if [ -f "$ROOT/assets/icon/notvscode-$1.png" ]; then
		cp "$ROOT/assets/icon/notvscode-$1.png" "$ICONSET_DIR/$2.png"
	else
		sips -z "$1" "$1" "$ROOT/assets/icon/notvscode-1024.png" --out "$ICONSET_DIR/$2.png" >/dev/null
	fi
}
for size in 16 32 128 256 512; do
	icon_png "$size" "icon_${size}x${size}"
	icon_png "$((size * 2))" "icon_${size}x${size}@2x"
done
iconutil -c icns "$ICONSET_DIR" -o "$APP/Contents/Resources/notvscode.icns"

if [ "$SIGN" = adhoc ]; then
	codesign --force --sign - --deep "$APP"
fi
plutil -lint "$APP/Contents/Info.plist" >/dev/null
if [ "$SIGN" = adhoc ]; then
	codesign --verify --deep --strict "$APP"
fi
echo "$APP"
