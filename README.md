<p align="center"><img src="docs/images/icon.png" width="112" alt="The notvscode icon: an N drawn with four lines"></p>

<h1 align="center">notvscode</h1>

<p align="center">A native code editor for the Mac that looks and works like VS Code, without Electron.<br>Written in Rust and drawn on the GPU, with coding agents built in.</p>

![The editor: explorer on the left, a Rust file in the middle, the chat on the right](docs/images/editor.png)

Same layout, same shortcuts, same command palette. Your `settings.json`, `keybindings.json` and
colour themes use the format you already know. Underneath there is no browser: one native process
draws everything.

## Against VS Code

<picture>
<source media="(prefers-color-scheme: dark)" srcset="docs/images/memory-dark.svg">
<img src="docs/images/memory-light.svg" alt="Memory used by notvscode and VS Code in five kinds of heavy work; the numbers are in the table and the results file">
</picture>

| | notvscode | VS Code 1.151.1 |
|---|---|---|
| Memory, one file of 12,000 lines | **168 MB** | 1,147 MB |
| Memory, fifty files open | **305 MB** | 1,275 MB |
| Memory, a file of 1 GB | **1,677 MB** | 2,338 MB |
| Highest memory, a file of 1 GB | **1,723 MB** | 2,451 MB |
| Start to text on screen, 12,000 lines | **0.18 s** | 0.57 s |
| Start to text on screen, 1 GB | **0.19 s** | 2.68 s |
| Start to all of the 1 GB loaded | **0.45 s** | 2.68 s |
| Processor while scrolling 12,000 lines | **47%** | 87% |
| Processor while scrolling 1,000,000 lines | **42%** | 82% |
| Late frames, scrolling 12,000 lines | 0 | 0 |
| Late frames, scrolling 1,000,000 lines | 0 | 0 |
| Slowest 1% of frames, 12,000 lines | **8.8 ms** | 10.3 ms |
| Work for a key, middle value | **2.4 ms** | 7.3 ms |
| Work for a key, slowest 1% | **5.2 ms** | 9.5 ms |

Both scroll at a steady 120 frames a second, and a late frame is one of about 1,200. Each app had a
single late frame in one of its six scrolling runs: notvscode in the 12,000 lines, VS Code in the
1,000,000.

Measured on 1 January 2027 on an Apple M5 with 24 GB and macOS 27.2.1, as the middle of three runs.
Processor time is a share of one core. Neither app had extensions, and VS Code a new profile. It
also does more than notvscode, such as debugging, and part of its memory pays for that.
[How it is measured, and how to run it yourself](scripts/bench-vscode/README.md) ·
[all results](docs/benchmarks/2027-01-01-vscode-1.151.1.json)

## What is in it

**Editor.** Many cursors, find and replace, folding, sticky scroll, bracket colours, minimap,
snippets, side-by-side and inline diffs. Syntax colours for 17 languages through Tree-sitter.
Files of a gigabyte open while they load.

**Language servers.** Completion, hover, go to definition, rename, code actions, inlay hints and
problems, from the language servers installed on your Mac.

**Terminal.** Built in, with splits, search and links.

**Coding agents.** A chat that runs the agent you already have, signed in with your own account,
over the [Agent Client Protocol](https://agentclientprotocol.com): Claude Code, Codex, Gemini CLI,
OpenCode, GitHub Copilot, Cursor, Kimi Code, Qwen Code, Goose, Cline, Amp and more. You approve
what an agent does and review its changes file by file.

**Git, in depth.** A commit graph, search by words, author or file, comparing branches, stashes,
worktrees, a planned rebase with undo, and blame beside the code. An agent can write the commit
message, explain or review a change, and split your changes into commits.

![The Git tab: commit graph, details of a commit and an explanation by an agent](docs/images/git-ai.png)

**VS Code extensions** from [Open VSX](https://open-vsx.org): linters, formatters, Docker and
database tools, themes and snippets. They run in a program of their own, which starts only when one
is needed. An extension with code stays off in a folder you have not trusted unless it says it is
made for that.

**Markdown preview** with `Cmd+Shift+V`, and **ten theme pairs** of our own, each with a day and a
night version. Export a template, edit the colours and import your own.

![The ten theme pairs](docs/images/themes.png)

<p>
<img src="docs/images/markdown.png" width="37%" alt="A Markdown file in the preview">
<img src="docs/images/git-light.png" width="61%" alt="The Git tab in the Mango Lassi Day theme">
</p>

## What is not in it

- **Parts of extensions:** icon themes, syntax grammars, debuggers and notebooks.
- **Debugging** and **remote development.**
- **Windows and Linux.** The core is portable; the app is built and tested on macOS only.

There is no download yet: build it yourself. It is young software, so keep your work in Git.

## Build it

You need macOS 12 or later on Apple silicon, [Rust](https://rustup.rs) (the right version is picked
by `rust-toolchain.toml`) and Xcode, whose Metal compiler builds the shaders.

```sh
git clone https://github.com/akhil-gautam/notvscode.git
cd notvscode
scripts/bundle.sh                       # builds target/bundle/notvscode.app
open target/bundle/notvscode.app
```

For development, `cargo run -p notvscode` starts it and `cargo test --workspace` runs the tests.

## How it is put together

| Folder | What it holds |
|---|---|
| `crates/core` | Text, syntax, settings, key bindings, Git, language servers, agents. No user interface. |
| `crates/ui` | The app, drawn with [GPUI](https://www.gpui.rs), the framework made for the Zed editor. |
| `crates/tools` | Measuring, fuzzing, and stand-ins for agents and language servers in tests. |
| `assets` | Fonts, icons, themes and key bindings. |
| `docs` | [Speed notes](docs/perf.md) and decisions. |

## Licence

[MIT](LICENSE). Some assets come from Visual Studio Code and others, under their own licences:
see [THIRD_PARTY.md](THIRD_PARTY.md).

notvscode is an independent project. It is not made or endorsed by Microsoft. Visual Studio Code is
a trademark of Microsoft.
