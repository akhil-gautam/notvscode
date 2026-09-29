#!/bin/sh
# Screenshot notvscode the way .superpowers/parity-ref/vscode-file.png was taken: a 1440x900 pt
# window showing ws/main.rs, captured while INACTIVE, without the window shadow. Then diff it.
#
# Needs Screen Recording permission for the terminal (System Settings > Privacy & Security).
# Usage: scripts/parity-shot.sh [out.png]
set -eu
out=${1:-target/parity/notvscode-file.png}
mkdir -p "$(dirname "$out")"
cargo build -q -p notvscode -p nv_parity_diff
ws=$(mktemp -d)/ws
mkdir -p "$ws"
printf 'fn main() {\n    println!("hello");\n}\n' > "$ws/main.rs"
./target/debug/notvscode "$ws/main.rs" &
pid=$!
trap 'kill $pid 2>/dev/null' EXIT
sleep 3
# Deactivate our window (the reference shows VS Code inactive).
osascript -e 'tell application "Finder" to activate'
sleep 1
id=$(swift scripts/window-id.swift notvscode)
screencapture -x -o -l "$id" "$out"
echo "captured $out"
./target/debug/parity_diff .superpowers/parity-ref/vscode-file.png "$out" \
    --out "$(dirname "$out")/diff.png"
