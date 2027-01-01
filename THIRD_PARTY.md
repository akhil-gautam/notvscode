# Third-party material

notvscode's own code is under the [MIT licence](LICENSE). These parts come from others and keep
their own licences. Each folder's `NOTICE.md` says exactly what was copied, from where, and what
was changed.

| What | From | Licence | Details |
|---|---|---|---|
| Default key bindings | Visual Studio Code, © Microsoft | MIT | [assets/keymaps](assets/keymaps/NOTICE.md) |
| Colour themes, colour registry | Visual Studio Code, © Microsoft | MIT | [assets/themes](assets/themes/NOTICE.md) |
| File icon theme, language table | Visual Studio Code, © Microsoft; Seti UI, © 2014 Jesse Weed | MIT | [assets/icon-themes](assets/icon-themes/NOTICE.md) |
| Codicons font (one blank glyph added) | © Microsoft | CC-BY-4.0 | [assets/fonts](assets/fonts/NOTICE.md) |
| Seti font | © 2014 Jesse Weed | MIT | [assets/fonts](assets/fonts/NOTICE.md) |
| Language configurations, snippets | Visual Studio Code, © Microsoft | MIT | [crates/core/editor](crates/core/editor/NOTICE.md) |
| Settings list (`crates/core/settings/data`) | generated from Visual Studio Code, © Microsoft | MIT | `scripts/gen_settings_schema.py` |
| GPUI, a dependency that is not copied here | Zed Industries | Apache-2.0 | [ADR 0001](docs/adr/0001-gpui-dependency.md) |

Every Rust dependency's licence is checked against the list in [deny.toml](deny.toml); GPL code is
refused.

Visual Studio Code is a trademark of Microsoft. notvscode is an independent project: Microsoft
neither makes nor endorses it.
