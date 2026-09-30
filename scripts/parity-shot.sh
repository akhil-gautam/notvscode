#!/bin/sh
# Screenshot notvscode the way .superpowers/parity-ref/vscode-file.png was taken: a 1440x900 pt
# window showing ws/main.rs, captured while INACTIVE, without the window shadow. Then diff it.
#
# Never steals focus: the app is launched with NOTVSCODE_BACKGROUND=1, so it neither activates
# nor makes its window key; it opens behind the frontmost app, inactive, and nothing has to be
# restored afterwards. `screencapture -l` captures the window even when other windows cover it.
#
# Needs Screen Recording permission for the terminal (System Settings > Privacy & Security).
# Usage: scripts/parity-shot.sh [out.png]
set -eu
out=${1:-target/parity/notvscode-file.png}
mkdir -p "$(dirname "$out")"
cargo build -q -p notvscode -p nv_parity_diff
tmp=$(mktemp -d)
ws=$tmp/ws
mkdir -p "$ws"
printf 'fn main() {\n    println!("hello");\n}\n' > "$ws/main.rs"
# The reference window: 1440x900 pt at (36, 41) on the primary display, pinned explicitly.
NOTVSCODE_BACKGROUND=1 NOTVSCODE_WINDOW_BOUNDS=36,41,1440,900 \
    ./target/debug/notvscode "$ws/main.rs" &
pid=$!
trap 'kill $pid 2>/dev/null; rm -rf "$tmp"' EXIT

# Wait up to 30 s for the window.
found=
i=0
while [ $i -lt 60 ]; do
    if ! kill -0 $pid 2>/dev/null; then
        echo "parity-shot: notvscode exited before opening its window" >&2
        exit 1
    fi
    if found=$(swift scripts/window-id.swift notvscode 2>/dev/null); then
        break
    elif [ $? -eq 2 ]; then
        echo "parity-shot: notvscode is the frontmost app; the capture must be inactive" >&2
        exit 1
    fi
    found=
    sleep 0.5
    i=$((i + 1))
done
if [ -z "$found" ]; then
    echo "parity-shot: no notvscode window after 30 s" >&2
    exit 1
fi
set -- $found
id=$1
if [ "$2x$3" != "1440x900" ]; then
    echo "parity-shot: window is $2x$3 pt, expected 1440x900" >&2
    exit 1
fi
sleep 1 # let the first frame (file loaded, highlighted) reach the screen
if ! screencapture -x -o -l "$id" "$out"; then
    echo "parity-shot: screencapture failed (Screen Recording permission?)" >&2
    exit 1
fi
echo "captured $out"
./target/debug/parity_diff .superpowers/parity-ref/vscode-file.png "$out" \
    --out "$(dirname "$out")/diff.png"
