# Performance notes and file-size thresholds

## Size thresholds (7E Task 23, pre-audit T23-07 and T23-11)

Several independent limits apply to a large file, in byte or UTF-16 units as named. They are
kept distinct on purpose (except `nv_fs::stream::STREAM_THRESHOLD`, aligned with the large-file
limit so a streamed document is large from its first frame):

| Threshold | Value | Units | Where | Effect |
|---|---|---|---|---|
| `nv_fs::encoding::GUESS_BYTES` | 64 KiB | bytes | `crates/core/fs/src/encoding.rs` | Window used to detect/guess encoding and BOM |
| `nv_syntax` `SYNC_PARSE_MAX_BYTES` | 256 KiB | bytes | `crates/core/syntax/src/syntax.rs` | Above this, parsing runs on a background job |
| `nv_fs::stream::FIRST_WINDOW` | 1 MiB | bytes | `crates/core/fs/src/stream.rs` | Head of a streamed document shown at once |
| `nv_syntax` `MAX_PARSE_BYTES` | 2 MiB | bytes | `crates/core/syntax/src/syntax.rs` | Files above this get no syntax tree |
| `nv_fs::stream::BATCH` | 4 MiB | bytes | `crates/core/fs/src/stream.rs` | Target tail batch size (cut after `\n`) |
| `nv_fs::stream::STREAM_THRESHOLD` / `LARGE_FILE_SIZE_THRESHOLD` | 20 MiB | file bytes / UTF-16 units | `crates/core/fs/src/stream.rs`, `crates/core/editor/src/large_file.rs` | Files at least 20 MiB stream; above 20 MiB UTF-16 (or 300 000 lines) `large_file` is set: tokenization, wrapping, folding, sticky scroll and word highlights off |
| `nv_lsp::MAX_SYNC_BYTES` | 50 MiB | bytes | `crates/core/lsp` | Documents above this are not opened on language servers |
| `nv_fs` `SYNTAX_SIZE_LIMIT` | 100 MiB | bytes | `crates/core/fs/src/lib.rs` | `meta.syntax_disabled` is true on load/stream |
| `LARGE_FILE_HEAP_OPERATION_THRESHOLD` | 256 MiB | UTF-16 units | `crates/core/editor/src/large_file.rs` | `heap_large` (`is_too_large_for_heap_operation`) |
| `workbench.editorLargeFileConfirmation` | 1024 MB (`1024 * 1024 * 1024` bytes, minimum 1 MB) | MB setting, bytes limit | `workbench` setting | Strictly above the limit, a local file opens the confirmation placeholder (Open Anyway / Configure Limit) |

## Streaming open deviations and limits (pre-audit T23-05, T23-07)

- VS Code streams into a text buffer factory and creates the model only after the whole file
  is read. notvscode shows the first window early (interface I2), read-only and with
  `Document::loading` set until the last batch. During the stream the document is never
  saved, backed up, opened on a language server or used as a workspace-edit source.
- One thread reads the file and builds its text. It hands the whole text so far over each time
  that has doubled up to 64 MiB, then only when half a second or more of reading is left, and
  once at the end; a late look gets the newest. The window puts the grown text in place in one
  step (`Buffer::grow_to`, `Op::Grow`), whatever its size.
- The outline of a text that parses in the background is built on a thread of its own
  (`Editor::refresh_document_symbols`, `poll_outline`), and a finished parse recolours the
  minimap `RECOLOUR_ROWS` rows per frame: neither fits in a frame with the text's own rows.
- Large-file mode is decided once from the file's byte length before the head is shown; it
  does not flip during the load and the large-file notice does not fire mid-load.
- `line_ending` is decided from whole-file counts (VS Code `PieceTreeTextBufferFactory`
  `t > e/2 ? "\r\n" : "\n"`). When the whole-file dominant ending differs from the head's
  (or the file changed on disk during the stream, or the stream fails late), the shell
  reloads the whole file in the background with `load`'s decoding, so the final document is
  byte-identical to a non-streamed open.
- Heap-operation features (Replace All, Format on models above 256 MiB) are not yet guarded
  by `heap_large` in this codebase; Replace All on a multi-hundred-megabyte file is not
  blocked here yet.

## Criterion benches and `perf-gate collect` (Task 22)

Benches live in `crates/tools/perf/benches/` and measure real work: syntax fixtures are under
`MAX_PARSE_BYTES` (2 MiB), with `highlight_viewport_after_edit` under `SYNC_PARSE_MAX_BYTES`
(256 KiB, in-place parse) and `highlight_viewport_after_edit_bg` above it (background parse,
with `wait_idle` inside the timed region). Every syntax setup asserts `disabled().is_none()`
and non-empty highlights; plan setups assert 100 rows are planned; find setups and iterations
assert `MATCHES_LIMIT` (19,999) matches. Fixture text never goes through the test DSL.
`buffer/insert_1m` times 1M `Rope::insert` calls per sample (`BatchSize::PerIteration`);
`buffer/edit_100k_break` times 100k `Buffer::edit` calls with `UndoGroup::Break` per sample.

Find and 1 GB load benches skip (printing why) unless `NV_PERF_CACHE` is set, and load benches
also require `NV_PERF_1GB=1` and cap RSS/time via `run_capped` in `run-all.sh`.

`perf-gate collect --criterion <dir> [--probe <dir>] --out <file>` reads
`<dir>/<group>/<bench>/new/estimates.json` (`median.point_estimate` in ns) and probe `*.json`
reports. A mapped bench with a missing or malformed `estimates.json`, a probe report with an
`error`, or an unreadable directory exits 2 with the path on stderr. Unmapped bench directories
are ignored. Probe metrics overwrite criterion metrics of the same name on merge.

Metric names emitted by benches (`perf/baselines.json`):

- `buffer/insert_1m` -> `insert_1m_ms` (ms); `buffer/edit_100k_break` -> `edit_100k_ms` (ms, pending).
- `syntax/highlight_viewport_after_edit` -> `highlight_viewport_after_edit_us` (us);
  `syntax/highlight_viewport_after_edit_bg` -> `highlight_viewport_after_edit_bg_us` (us, pending);
  `syntax/highlight_wide_root_array` -> `highlight_wide_root_array_us` (us).
- `plan/plan_100_rows` -> `plan_100_rows_us` (us).
- `load/stream_first_window_1gb` -> `open_1gb_first_window_ms` (ms);
  `load/load_1gb` -> `open_1gb_full_ms` (ms, informational, whole-file path).
- `find/find_1m_lines` -> `find_1m_lines_ms` (ms).

## In-app probe (Task 24)

Build the probe binary with `cargo build --release -p notvscode --features probe`. The feature
turns on `gpui/profiler` only. In a binary without `probe`, `NOTVSCODE_PROBE` only logs a
warning and changes nothing.

`NOTVSCODE_PROBE` must never run against a real user's data. With the `probe` feature and
`NOTVSCODE_PROBE` set, `main` skips the instance claim (never forwards), session restore and
session writes, backup and trust pruning, git askpass installation, login-shell environment
capture, and agent detection (`AgentHostGlobal` gets `agents: Some(Agents::default())`, an
empty list). Every probe run must have an `HOME` that differs from the `getpwuid(getuid())`
home directory; otherwise it writes an `error` report to `NOTVSCODE_PROBE_OUT` (when set) and
exits `3`. Scripts additionally give each launch a fresh `HOME` and `TMPDIR`.

Probe environment variables:
- `NOTVSCODE_PROBE`: `cold-start`, `typing`, `scroll`, `paint`, `open-1gb`, `idle`, or `tabs` (visits every file of a folder).
- `NOTVSCODE_PROBE_PHASES`, `NOTVSCODE_PROBE_HOLD_SECS`: for `scripts/bench-vscode`, which measures from outside: a file that gets a line `<name> <unix ms>` at each step, and how long the app stays open at the end. With the first, `scroll` and `typing` report more numbers.
- `NOTVSCODE_PROBE_OUT`: JSON report path, shape `{"scenario":..,"metrics":{"m":{"value":..,"unit":..}},"error":..?}` (`error` omitted when `None`).
- `NOTVSCODE_PROBE_FILE`: file the scenario opens (`idle`: fixture folder, up to five files opened as tabs).
- `NOTVSCODE_PROBE_LARGE_FILE` (typing only): optional 100,000-line file for the informational second typing phase.
- `NOTVSCODE_PROBE_HZ` (default 120), `NOTVSCODE_PROBE_READY` (file `idle` writes once settled), `NOTVSCODE_PROBE_IDLE_HOLD_SECS` (default 60).

Every scenario has an internal deadline below its script `run_capped` limit and exits with
code `0` (success report written) or `3` (report with `error`, and no numbers in `metrics` on
error for `scroll`). `idle` writes the ready marker and the external `idle-rss.sh` writes the
`idle_rss_mb` report.

Metrics and what they measure:
- `cold_start_ms` (ms): `now_unix_ms - process_start_unix_ms` (`proc_pidinfo` `PROC_PIDTBSDINFO`
  `pbi_start_tvsec`/`pbi_start_tvusec`) when a key first lands in a new file opened in the
  first frame (the app opens on Welcome, which takes no text). A key is pressed on every frame until one does.
- `keystroke_p99_ms` (ms): **gated** typing on a Rust file **under 2 MiB with syntax enabled**.
  gpui's `Window::dispatch_keystroke` runs `end_input` for the KeyDown dispatch *before*
  `dispatch_input` inserts text (`window.rs` `dispatch_keystroke`), so the profiler's
  `latency_histogram` does not cover text insertion. The probe therefore measures itself:
  `Instant` taken immediately before `dispatch_keystroke` until a task that runs right after the
  same turn's draw and present. That is keystroke to submitted frame, without the wait for the
  next display refresh (a frame-to-frame clock could never read below 8.3 ms at 120 Hz). A turn
  that drew nothing is no sample. 1,000 keys, one every second frame: with one in every frame the
  display's queue fills up and the turn also waits for a refresh. Text insertion (`len_bytes` growth) is asserted,
  and fewer than 90% recorded samples yields `error: "latency not recorded"` (exit 3).
- `typing_mid_draw_dropped` (count, pending): profiler `mid_draw_events_dropped` delta in that run.
- `keystroke_100k_p99_ms` (ms, pending, informational): same measurement on the 100,000-line
  file (over the 2 MiB parse cap, so syntax is off).
- `scroll_1m_dropped_frames` (count) and `scroll_1m_draw_p99_ms` (ms): 10 s of scrolling 3
  rows/frame on the 1,000,000-line fixture. The probe times each present itself (gpui records
  intervals for the active window only); the draws of the file opening are left out. `detect_hz` of frame intervals is cross-checked
  against `NOTVSCODE_PROBE_HZ`: below `0.8 * hz` the report is an error with no metrics.
- `paint_100_rows_p99_ms` (ms): 600 forced redraws on the 100,000-line file (`Window::draw`
  p99, an upper bound on `EditorElement` prepaint + paint). Counts rows laid out
  (`visible_ranges()`); below 100 rows is an `error` (a 2000 pt window is constrained by AppKit).
  The run uses 8 px rows (`editor.fontSize` 6, `editor.lineHeight` 8, no minimap, breadcrumbs or status bar) so that 100
  rows fit on a laptop's display.
- `open_1gb_first_window_ms` and `open_1gb_full_ms` (ms): `open_path` then Open Anyway
  (`Workbench::open_large_file_anyway`, since the fixture exceeds the 1024 MB confirmation
  limit). First window is measured from the open command to the presented frame after text
  appears; full is until `Document::loading` is false.
- `idle_rss_mb` (MB): written by `idle-rss.sh` from `ps -o rss=` samples (max KB / 1024).
  Five tabs of 1,000 lines each, a terminal and the agent panel. Big source files cost more: a
  syntax tree is many times its text, about 26 MB for a 670 KB Rust file (five of them: 254 MB,
  2026-12-30).

A locked screen draws no window, so every scenario but `idle` reports `the screen is locked`
at once. The window opens above other apps, without taking their keyboard; while it is hidden, or
another space is shown, it is not drawn, and the scenario runs into its deadline. Measure on a
Mac nobody is using: other load doubles the typing numbers.

## Perf scripts, isolation and watchdogs (Task 24, audit G-01–G-05)

Scripts live in `scripts/perf/` (`lib.sh`, `cold-start.sh`, `idle-rss.sh`, `run-all.sh`).
`scripts/test-perf-scripts.sh` tests them with fake binaries and a fake `ps` only (never starts
cargo, the app or an agent CLI):

    bash scripts/test-perf-scripts.sh

All scripts refuse to run (exit 2) when `PERF_WORK` is unset, empty, `/`, the `$HOME` directory
or the `getpwuid` home directory (including symlinks resolving there). Only `mktemp` directories
created by the scripts (`home.*`, `tmp.*`, `cold-start.*`, `idle-rss.*` under `PERF_WORK`) are ever
deleted (`perf_clean_dir` prefix guard); `PERF_WORK` itself and pre-existing directories in it are
left alone.

`run_capped <secs> <rss_mb> cmd...` starts the command, finds its child and all descendants via
`pgrep -P` (parent-pid links, never by process name) and sums `ps -o rss= -p <pids>` every
0.5 s. Past the deadline it sends TERM then KILL by numeric pid and exits `124`; past the RSS cap
it does the same and exits `137`. Both write a probe-format `{"scenario":..,"metrics":{},"error":..}`
report to `PERF_ERROR_REPORT` (defaulting to `NOTVSCODE_PROBE_OUT`) when set. A normal child exit
passes through its exit code and writes no report. A missing app report is turned into an
`error: "no report"` report (exit 3).

Every app launch runs through `env -i` with only: a fresh `HOME` (also as `CFFIXED_USER_HOME`,
which AppKit's preferences follow) and a fresh `TMPDIR` under
`PERF_WORK` (both deleted after the run), `PATH=/usr/bin:/bin:/usr/sbin:/sbin` (no agent CLI
directories), `NOTVSCODE_BACKGROUND=1`, and the scenario's `NOTVSCODE_PROBE*` variables.
No single-instance socket, session, backup or trust state is shared with the user's app.

`run-all.sh` writes release artefacts to `CARGO_TARGET_DIR=$PERF_TARGET` with
`CARGO_INCREMENTAL=0` and `CRITERION_HOME=$PERF_WORK/criterion` (default `PERF_TARGET` is
`$PERF_WORK/release-target`; a `PERF_TARGET` inside the worktree or `p7-target` is refused).
It calls `perf-gate fixtures --prune` under `run_capped`, runs `cargo bench -p nv_perf` with
`NV_PERF_1GB=1`, then typing (small <2 MiB syntax file -> `keystroke_p99_ms`, 100k file ->
`keystroke_100k_p99_ms`), scroll, paint, `open-1gb`, `idle-rss.sh` and `cold-start.sh` (10 runs,
median, even = mean of the middle two), merges with `perf-gate collect --criterion "$CRITERION_HOME"
--probe <reports> --out ${OUT:-$PERF_WORK/run.json}` (probe values win for shared names) and prints
`du -sh "$PERF_TARGET"` last. `DRY_RUN=1` prints every step in order without running anything.

`run_capped` caps from audit G-02:
- cold start: 30 s / 1024 MB
- typing, scroll, paint: 120 s / 2048 MB
- open-1gb: 180 s / 6144 MB
- idle: 90 s / 1024 MB
- benches: 1800 s / 6144 MB (fixtures: 900 s / 4096 MB; small fixture prep: 120 s / 1024 MB)

## The gate and its baselines (Task 26)

`.github/workflows/perf.yml` runs `run-all.sh` every night, on a pull request labelled `perf`
(never for a fork: the runner is our own machine), and by hand. It then runs

    perf-gate check --baselines perf/baselines.json --run "$PERF_WORK/run.json" [--targets]

which fails on a gated metric more than 10% worse than its baseline, or missing. `--targets`
also checks the spec's absolute numbers.

First run on a new machine:
1. All metrics start pending: they are printed and gate nothing.
2. Start the workflow by hand with `bless`. It uploads `baselines-proposed.json`; CI never
   commits or pushes.
3. Compare it with the targets. A metric over its target is a bug to fix, not a baseline to
   accept. Then commit the file, with the machine from `baselines-machine.txt`.

To accept a change that costs time on purpose, run `perf-gate update --only <metric>` in the pull
request and say why in its text.

The machine needs a 120 Hz display (or a dummy plug set to 120 Hz), logged in and unlocked, with
nothing covering the window. Numbers from different machines are not comparable.
