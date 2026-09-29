# ADR 0001: gpui as a git dependency pinned to a Zed release tag

Status: accepted (2026-09-29)

## Decision
Depend on `gpui` and `gpui_platform` via `git = "https://github.com/zed-industries/zed", tag = "v1.21.0"`.
Cargo resolves Zed's workspace-inherited dependencies for the gpui closure (23 Zed-sourced packages in `Cargo.lock`) automatically.

## Measured
Clean `cargo build -p notvscode` on Apple M4, 10 cores, 16 GB: 1 min 1 s (`cargo clean` first, git sources already fetched; measured in Task 1 Step 3).
Threshold: if a clean build exceeds 3 min, switch to a vendored mirror (spec §1 fallback).

## Bump checklist (monthly)
1. Read the Zed release notes for gpui changes between tags.
2. Update both `tag = "..."` values in `Cargo.toml` and `[patch.crates-io]` if Zed's patch set changed
   (compare `[patch.crates-io]` in the new tag's `Cargo.toml`).
3. `cargo build --workspace && cargo test --workspace`.
4. Traits most likely to change: `Element` (request_layout/prepaint/paint signatures),
   `EntityInputHandler`, `KeystrokeEvent`, `WindowOptions`/`TitlebarOptions`.
5. `cargo deny check licenses`.
