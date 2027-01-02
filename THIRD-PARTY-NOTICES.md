# Third-party notices

eXposition contains the works of others that are listed here. Each keeps its own license, and none of these licenses covers eXposition itself. Names and marks belong to their owners.

## In this repository

| What | From | License |
|---|---|---|
| The table of Lean's abbreviations, shortened and changed | The Unicode input of the [Lean 4 extension for VS Code](https://github.com/leanprover/vscode-lean4), by the Lean project and its contributors. [What is different](crates/exposition-workspace/src/lean/ABBREVIATIONS.md) | [Apache License 2.0](crates/exposition-workspace/src/lean/LICENSE-vscode-lean4.txt) |
| Icons in `crates/exposition-app/assets/icons`, some of them changed, and `note.svg` drawn to match | [Lucide](https://lucide.dev), in part from [Feather](https://github.com/feathericons/feather) | [ISC License, and MIT License for those from Feather](crates/exposition-app/assets/icons/LICENSE-Lucide.txt) |
| Icons of files in `crates/exposition-app/assets/files` | [Material Icon Theme](https://github.com/material-extensions/vscode-material-icon-theme) | [MIT License](crates/exposition-app/assets/files/LICENSE-Material-Icon-Theme.txt) |
| The font eXposition Sans in `crates/exposition-workspace/tests/fonts`, for tests only | [IBM Plex Sans](https://github.com/IBM/plex), changed and renamed | [SIL Open Font License 1.1](crates/exposition-workspace/tests/fonts/LICENSE-eXposition-Sans.txt) |

## In the programs that are built from it

| Program | Contains | License |
|---|---|---|
| `exposition.exe` | [XVC Core](https://github.com/Asztra-Systems/XVC-Core), whose crate `xvc-base` is also in `exposition-runtime.exe` | [Apache License 2.0](https://github.com/Asztra-Systems/XVC-Core/blob/6d5fbdd297328587041c4bdbc46f2bb14de50725/LICENSE) |
| | The font eXposition Sans and further icons from Lucide, both by way of XVC Core | [SIL Open Font License 1.1](https://github.com/Asztra-Systems/XVC-Core/blob/6d5fbdd297328587041c4bdbc46f2bb14de50725/crates/xvc-core/assets/fonts/LICENSE-eXposition-Sans.txt), [ISC and MIT License](https://github.com/Asztra-Systems/XVC-Core/blob/6d5fbdd297328587041c4bdbc46f2bb14de50725/crates/xvc-core/assets/icons/LICENSE-Lucide.txt) |
| | [Floem](https://github.com/lapce/floem) | MIT License |
| | `imbl` and `imbl-sized-chunks`, unchanged | Mozilla Public License 2.0 |
| All three | [hayro](https://github.com/LaurenzV/hayro). In `exposition.exe` and `exposition-typst.exe` with the Foxit fonts of PDFium for PDFs that bring none, and Adobe's tables of characters | Apache License 2.0 or MIT License. The fonts and tables: BSD 3-Clause License |
| `exposition-typst.exe` | The compiler of [Typst](https://github.com/typst/typst) | Apache License 2.0 |
| | Its fonts: Libertinus Serif, New Computer Modern and DejaVu Sans Mono | SIL Open Font License 1.1. GUST Font License, except `NewCM10-Regular`: GNU General Public License 3 or later with exceptions for fonts and their distribution. License of Bitstream Vera and Arev |
| | Styles for citations and their languages, from the [Citation Style Language](https://citationstyles.org) | Creative Commons BY-SA 3.0 |
| | Patterns for hyphenation, and definitions for coloring code | Various: [hyphenation](packaging/windows/licenses/LICENSES-hyphenation.txt), by way of [hypher](https://github.com/typst/hypher), and [coloring](packaging/windows/licenses/LICENSES-syntaxes.txt), by way of [two-face](https://github.com/CosmicHorrorDev/two-face) |
| | `option-ext`, unchanged | Mozilla Public License 2.0 |

These and all other Rust libraries are pinned in `Cargo.lock`. TexLab, Tinymist, Lean and the LaTeX distributions are programs of their own. They are not part of eXposition.

The folder `tools/lemma` of a build that is made to be used elsewhere has Lemma, with a Python, its libraries and a solver. Lemma is a project of its own, and the licenses of everything in it are in `THIRD-PARTY-NOTICES.txt` and `LICENSE` in that folder.

## Before you pass a built program on

Whoever passes on one of these programs has to put the texts of all licenses beside it: those above, those of every Rust library in it, and the notices of the standard library of Rust. [`packaging/windows/build.ps1`](packaging/windows/README.md) makes a folder with the three programs, Lemma and all of these. In it, `licenses/Rust-crates.txt` names each library with its license, its source and the text that came with it.

One thing is open, so that folder is for private tests only. The exception under which `NewCM10-Regular` may be part of a program asks that the program has a license compatible with the GNU General Public License 3. eXposition has no license as a whole.
