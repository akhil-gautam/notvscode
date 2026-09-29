Theme JSON files copied verbatim from VS Code 1.139.1's bundled `extensions/theme-defaults/themes/` (microsoft/vscode, MIT, © Microsoft). Dark 2026 / Light 2026 are the default themes of that release.

`color-registry.json` is VS Code 1.139.1's workbench color registry (every `registerColor` id with its dark / light / hcDark / hcLight default), extracted from the shipped `workbench.desktop.main.js` (microsoft/vscode, MIT, © Microsoft) and reduced to `id` + `defaults` with `jq '[.[] | {id, defaults}]'`.
