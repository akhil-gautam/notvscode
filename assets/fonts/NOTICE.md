`codicon.upstream.ttf` is the Codicons icon font (version 1.15, `@vscode/codicons` 0.0.46) as shipped in VS Code 1.139.1 (`Contents/Resources/app/out/media/codicon.ttf`, SHA-256 `77f902557231f95c4c71ae517d09a1a842753656f5f665086b3e5ad8095538da`), unmodified. © Microsoft Corporation, licensed under CC-BY-4.0 (https://github.com/microsoft/vscode-codicons, https://creativecommons.org/licenses/by/4.0/).

`codicon.ttf` is a modified version of that font, derived from it by `tools/patch-codicon.py` and licensed under the same CC-BY-4.0 terms. Modification: one empty glyph (no outline, 300-unit advance) is added and U+006D ('m') is mapped to it in every Unicode `cmap` subtable, with the OS/2 first-character index updated to match, because gpui refuses to load a font without an 'm' glyph. Every icon glyph, codepoint and metric is unchanged.

`codicon-sync.svg` is the `sync` glyph (U+EA77) of `codicon.upstream.ttf` drawn as an SVG path by `python3 tools/codicon-svg.py sync 0xEA77` (the outline unchanged, the y axis flipped into the font's 300-unit em box), so that `$(sync~spin)` can turn; it is licensed under the same CC-BY-4.0 terms.

## Disclaimer of warranties

Both fonts and `codicon-sync.svg` are provided under CC-BY-4.0, whose Section 5 disclaims all warranties and limits liability. Quoted verbatim from the licence (Creative Commons Attribution 4.0 International, https://creativecommons.org/licenses/by/4.0/legalcode):

```
Section 5 -- Disclaimer of Warranties and Limitation of Liability.

  a. UNLESS OTHERWISE SEPARATELY UNDERTAKEN BY THE LICENSOR, TO THE
     EXTENT POSSIBLE, THE LICENSOR OFFERS THE LICENSED MATERIAL AS-IS
     AND AS-AVAILABLE, AND MAKES NO REPRESENTATIONS OR WARRANTIES OF
     ANY KIND CONCERNING THE LICENSED MATERIAL, WHETHER EXPRESS,
     IMPLIED, STATUTORY, OR OTHER. THIS INCLUDES, WITHOUT LIMITATION,
     WARRANTIES OF TITLE, MERCHANTABILITY, FITNESS FOR A PARTICULAR
     PURPOSE, NON-INFRINGEMENT, ABSENCE OF LATENT OR OTHER DEFECTS,
     ACCURACY, OR THE PRESENCE OR ABSENCE OF ERRORS, WHETHER OR NOT
     KNOWN OR DISCOVERABLE. WHERE DISCLAIMERS OF WARRANTIES ARE NOT
     ALLOWED IN FULL OR IN PART, THIS DISCLAIMER MAY NOT APPLY TO YOU.

  b. TO THE EXTENT POSSIBLE, IN NO EVENT WILL THE LICENSOR BE LIABLE
     TO YOU ON ANY LEGAL THEORY (INCLUDING, WITHOUT LIMITATION,
     NEGLIGENCE) OR OTHERWISE FOR ANY DIRECT, SPECIAL, INDIRECT,
     INCIDENTAL, CONSEQUENTIAL, PUNITIVE, EXEMPLARY, OR OTHER LOSSES,
     COSTS, EXPENSES, OR DAMAGES ARISING OUT OF THIS PUBLIC LICENSE OR
     USE OF THE LICENSED MATERIAL, EVEN IF THE LICENSOR HAS BEEN
     ADVISED OF THE POSSIBILITY OF SUCH LOSSES, COSTS, EXPENSES, OR
     DAMAGES. WHERE A LIMITATION OF LIABILITY IS NOT ALLOWED IN FULL OR
     IN PART, THIS LIMITATION MAY NOT APPLY TO YOU.

  c. The disclaimer of warranties and limitation of liability provided
     above shall be interpreted in a manner that, to the extent
     possible, most closely approximates an absolute disclaimer and
     waiver of all liability.
```

The app shows this attribution, the licence, the warranty notice and the modification in its About dialog (`nv_icons::NOTICE`).

## Seti

`seti.upstream.ttf` is the Seti file-icon font shipped in VS Code 1.139.1 (`extensions/theme-seti/icons/seti.woff`, sha256 `b127762058f89b37b08d76185e3b0558f5c28859e39a3840a27cb28b9739d6e2`), converted from WOFF to TrueType with fontTools 4.62.1 (`TTFont(woff, recalcTimestamp=False, recalcBBoxes=False); font.flavor = None; font.save(ttf)`, reproducible); glyphs unchanged. `seti.ttf` is derived from it by `python3 tools/patch-codicon.py assets/fonts/seti.upstream.ttf assets/fonts/seti.ttf` (the same empty 'm' glyph, so gpui loads it); every icon glyph, codepoint and metric is unchanged. From Seti UI (https://github.com/jesseweed/seti-ui), Copyright (c) 2014 Jesse Weed, MIT License:

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

The app shows this notice in its About dialog (`nv_icon_theme::NOTICE`).
