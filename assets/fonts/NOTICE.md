`codicon.upstream.ttf` is the Codicons icon font (version 1.15, `@vscode/codicons` 0.0.46) as shipped in VS Code 1.139.1 (`Contents/Resources/app/out/media/codicon.ttf`, SHA-256 `77f902557231f95c4c71ae517d09a1a842753656f5f665086b3e5ad8095538da`), unmodified. © Microsoft Corporation, licensed under CC-BY-4.0 (https://github.com/microsoft/vscode-codicons, https://creativecommons.org/licenses/by/4.0/).

`codicon.ttf` is a modified version of that font, derived from it by `tools/patch-codicon.py` and licensed under the same CC-BY-4.0 terms. Modification: one empty glyph (no outline, 300-unit advance) is added and U+006D ('m') is mapped to it in every Unicode `cmap` subtable, with the OS/2 first-character index updated to match, because gpui refuses to load a font without an 'm' glyph. Every icon glyph, codepoint and metric is unchanged.

## Disclaimer of warranties

Both fonts are provided under CC-BY-4.0, whose Section 5 disclaims all warranties and limits liability. Quoted verbatim from the licence (Creative Commons Attribution 4.0 International, https://creativecommons.org/licenses/by/4.0/legalcode):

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
