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
