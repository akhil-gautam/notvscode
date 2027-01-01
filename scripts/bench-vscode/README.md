# notvscode against VS Code

Runs both apps through the same heavy work, one after the other, on the same screen.

```sh
cargo build --release -p notvscode --features probe
cargo run --release -p nv_perf --bin perf-gate -- fixtures --dir /path/to/fixtures
node scripts/bench-vscode/compare.mjs \
  --notvscode target/release/notvscode \
  --vscode "/Applications/Visual Studio Code.app" \
  --fixtures /path/to/fixtures --work /path/to/scratch
```

Needs a Mac with a 120 Hz display that nobody is using: windows open and take the keyboard. Both
apps get an empty home folder and profile; your own settings, extensions and keychain are not read.

A run only counts when all other programs together used less than two of the processor's cores
meanwhile; otherwise it is done again. `--resume` goes on from the runs already in `--out`.

| Name | The work |
|---|---|
| `one-file` | One Rust file of 12,000 lines, then ten seconds of nothing |
| `fifty-tabs` | Fifty Rust files of 1,000 lines, each one visited |
| `one-gb` | A text file of 1 GB |
| `scroll-code` | Ten seconds of scrolling through the 12,000 lines, three rows a frame, with syntax colours |
| `scroll-million` | The same through a file of 1,000,000 lines |
| `typing` | 1,000 keys in the middle of the 12,000 lines |

## What the numbers are

- **Memory** is the physical footprint, which Activity Monitor calls Memory, added up over the app
  and every process it started. `sampler.py` reads it from outside ten times a second, the same way
  for both.
- **Processor** is the time all those processes used while scrolling. 100% is one core kept busy.
- **Frames** are counted where each app draws: at each present in notvscode, at each animation frame
  of the window in VS Code. A frame is late after more than 1.5 refreshes. Work VS Code does after
  that, in its compositor and GPU process, can only make its real frames later, and is not counted.
- **A key** is the main thread's work from the key to the frame that shows it, without the wait for
  the display's next refresh, in both. VS Code's other threads and processes are again left out.
- **Time to text** is from starting the program to the file's first lines on screen. Both have
  been started once before, so that their caches exist.

## What to keep in mind

- No VS Code extensions are installed. Each one adds to its memory.
- The files are Rust, for which neither app starts a language server here.
- VS Code does more than notvscode does: it hosts extensions, debuggers and remote sessions.
- Both apps turn syntax colours off in the 1,000,000-line and 1 GB files.
