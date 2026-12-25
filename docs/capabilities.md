# Capabilities and limitations

What works in the prototype, how it was checked, and what has not been tried. For how each part behaves, see [functionality.md](functionality.md).

"Test" means `cargo test` covers it. "Driven" means it was exercised in the running application on Windows 11, by a script that clicks, drags and types, with the file on disk compared afterwards.

## Works

| Capability | Checked by |
|---|---|
| Edit, autosave, reopen with the same text | Driven |
| Keep line endings, byte order mark, and newer edits during a save | Test |
| Never overwrite a file another program changed | Test, driven |
| Build with `pdflatex` and show the pages | Test, driven |
| Keep the last good pages when a build fails, and list the errors | Test, driven |
| Combine edits into one waiting build; drop late results | Test |
| Select a theorem on the page and get its source | Test, driven |
| Double-click a passage to show its source | Driven |
| Place edits in text that has moved | Test, driven |
| Withhold both edits when a target changed | Test, driven |
| Undo one edit by keyboard and the rest from the response | Test, driven |
| Keep the reading position after rebuild, zoom, hide and resize | Driven |
| Zoom from 50% to 300% in any order without losing a page | Test, driven |
| Scroll through a 90-page paper at 69% to 200% | Driven |
| Run without LaTeX: editing and saving work, and the window says what to install | Driven |

## Limitations

**Lemma**
- Both answers are scripted. No model, provider or network is involved.
- The correction is offered only for the theorem in the sample paper.
- Conversations are not kept when the window closes.

**Papers**
- One file at a time. A paper that uses `\input` compiles, but only the opened file can be edited and linked to the page.
- `pdflatex` only. BibTeX and Biber are not run, so citations stay unresolved unless the bibliography is in the file.
- Files must be UTF-8.
- Builds stop after two minutes. A 90-page paper takes about 6 seconds to rebuild, the sample a quarter of a second.
- Text produced by macros, and some symbols, may have no exact source. Double-clicking there may do nothing.
- Pages cannot be searched, printed or exported.

**Editor**
- No search, completion or spelling check.
- Undo history is lost when the application closes.
- Mathematics in Lemma's messages is set in one line. Fractions and displayed formulas are not supported.

**Security**
- Papers are compiled with your permissions and no sandbox. Shell escape is off. Open only papers you trust.

**Interface**
- One dark theme and no settings. Size and layout are not remembered.

## Not tested

- macOS and Linux.
- Display scaling other than 100%, and several monitors.
- Screen readers. Controls have names, but none has been tried with one.
- Input methods for Chinese, Japanese or Korean.
- Long papers, beyond building and scrolling one of 90 pages made of plain text.
- The system's folder dialog, which opens from the explorer.
- Release builds and installation.
