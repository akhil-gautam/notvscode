# Performance notes and file-size thresholds

## Size thresholds (7E Task 23, pre-audit T23-07 and T23-11)

Several independent limits apply to a large file, in byte or UTF-16 units as named. They are
kept distinct on purpose (except `nv_fs::stream::STREAM_THRESHOLD`, aligned with the large-file
limit so a streamed document is large from its first frame):

| Threshold | Value | Units | Where | Effect |
|---|---|---|---|---|
| `nv_fs::encoding::GUESS_BYTES` | 64 KiB | bytes | `crates/core/fs/src/encoding.rs` | Window used to detect/guess encoding and BOM |
| `nv_syntax` `SYNC_PARSE_MAX_BYTES` | 1 MiB | bytes | `crates/core/syntax/src/syntax.rs` | Above this, parsing runs on a background job |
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
(1 MiB, in-place parse) and `highlight_viewport_after_edit_bg` above 1 MiB (background parse,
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
- `NOTVSCODE_PROBE`: `cold-start`, `typing`, `scroll`, `paint`, `open-1gb`, or `idle`.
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
  `pbi_start_tvsec`/`pbi_start_tvusec`) once two `on_next_frame` callbacks and a `defer` have
  run, only after a keystroke dispatch changed the editor buffer (otherwise `error: "not editable"`).
- `keystroke_p99_ms` (ms): **gated** typing on a Rust file **under 2 MiB with syntax enabled**.
  gpui's `Window::dispatch_keystroke` runs `end_input` for the KeyDown dispatch *before*
  `dispatch_input` inserts text (`window.rs` `dispatch_keystroke`), so the profiler's
  `latency_histogram` does not cover text insertion. The probe therefore measures itself:
  `Instant` taken immediately before `dispatch_keystroke` to the next `on_next_frame` callback
  (which runs after that frame's draw/present). Text insertion (`len_bytes` growth) is asserted,
  and fewer than 90% recorded samples yields `error: "latency not recorded"` (exit 3).
- `typing_mid_draw_dropped` (count, pending): profiler `mid_draw_events_dropped` delta in that run.
- `keystroke_100k_p99_ms` (ms, pending, informational): same measurement on the 100,000-line
  file (over the 2 MiB parse cap, so syntax is off).
- `scroll_1m_dropped_frames` (count) and `scroll_1m_draw_p99_ms` (ms): 10 s of scrolling 3
  rows/frame on the 1,000,000-line fixture. `detect_hz` of frame intervals is cross-checked
  against `NOTVSCODE_PROBE_HZ`: below `0.8 * hz` the report is an error with no metrics.
- `paint_100_rows_p99_ms` (ms): 600 forced redraws on the 100,000-line file (`Window::draw`
  p99, an upper bound on `EditorElement` prepaint + paint). Counts rows laid out
  (`visible_ranges()`); below 100 rows is an `error` (a 2000 pt window is constrained by AppKit).
- `open_1gb_first_window_ms` and `open_1gb_full_ms` (ms): `open_path` then Open Anyway
  (`Workbench::open_large_file_anyway`, since the fixture exceeds the 1024 MB confirmation
  limit). First window is measured from the open command to the presented frame after text
  appears; full is until `Document::loading` is false.
- `idle_rss_mb` (MB): written by `idle-rss.sh` from `ps -o rss=` samples (max KB / 1024).
