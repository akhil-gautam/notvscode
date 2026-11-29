`src/language_config.rs` copies the `autoClosingPairs`, `surroundingPairs` and
`autoCloseBefore` entries of the `language-configuration.json` files shipped with Visual
Studio Code 1.139.1 (MIT, © Microsoft): `extensions/rust`, `extensions/javascript`,
`extensions/typescript-basics`, `extensions/json`, `extensions/markdown-basics` and
`extensions/python`, plus the plain-text configuration registered in the workbench bundle.
Re-copy them from the installed VS Code when bumping VS Code parity.

`assets/snippets/*.code-snippets` are copied byte for byte from Visual Studio Code 1.143.0
(MIT, © Microsoft): `extensions/{cpp,html,java,javascript,typescript-basics,markdown-basics}/snippets`.
Re-copy them from the installed VS Code when bumping VS Code parity.
