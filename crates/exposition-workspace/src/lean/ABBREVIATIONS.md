# Where the abbreviations come from

`abbreviations.txt` follows the Unicode input of the [Lean 4 extension for VS Code](https://github.com/leanprover/vscode-lean4), by the Lean project and its contributors, under the [Apache License 2.0](LICENSE-vscode-lean4.txt). Its table is [`lean4-unicode-input/src/abbreviations.json`](https://github.com/leanprover/vscode-lean4/blob/dead846a035f42dc13beb7619ac779538e6ddf6e/lean4-unicode-input/src/abbreviations.json). The extension comes without a NOTICE file.

It is not a copy of that table: it is shorter, in another format and order, and changed. There is no record of the version it began from, and it differs from every one that was looked at. Compared with the version linked above, from September 30, 2026:

| Names | |
|---|---|
| In eXposition | 461 |
| In the extension | 1,865 |
| In both, with the same symbol | 362 |
| In both, the same except that the place of the caret is written `$` here and `$CURSOR` there | 8 |
| In both, with another result | 24 |
| In eXposition only | 67 |

The 24 with another result:

| Name | Here | There |
|---|---|---|
| `\n` | `¬` | `\n` |
| `\A` | `∀` | `𝔸` |
| `\i` | `∈` | `∩` |
| `\sup` | `⊇` | `⊔` |
| `\P` | `𝒫` | `Π` |
| `\c` | `ᶜ` | `χ` |
| `\join` | `⨆` | `⊔` |
| `\meet` | `⨅` | `⊓` |
| `\models` | `⊨` | `⊧` |
| `\norm` | `‖` | `‖$CURSOR‖` |
| `\Pi` | `∏` | `Π` |
| `\coprod` | `∐` | `⨿` |
| `\int` | `∫` | `ℤ` |
| `\quot` | `⟦$⟧` | `⧸` |
| `\O` | `𝓞` | `Ø` |
| `\b0` | `𝟬` | `𝟘` |
| `\ve` | `ε` | `ě` |
| `\X` | `Ξ` | `⨯` |
| `\p` | `π` | `Π` |
| `\...` | `…` | `⋯` |
| `\blacksquare` | `∎` | `▪` |
| `\diamond` | `◇` | `⋄` |
| `\tr` | `▸` | `⬝` |
| `\=o` | `=o[$]` | `≗` |

A `$` in the table is where the caret goes. Do not write notes into `abbreviations.txt`: each of its lines is read as an abbreviation.
