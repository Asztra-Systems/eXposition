# Capabilities and limitations

What works in the prototype, how it was checked, and what has not been tried. For how each part behaves, see [functionality.md](functionality.md).

"Test" means `cargo test` covers it. "Process test" means `cargo test` runs the real `lemma.exe` against a stand-in for the window. "Driven" means it was exercised in the running application on Windows 11, by a script that clicks, drags and types, with the file on disk compared afterwards.

## Works

| Capability | Checked by |
|---|---|
| Edit, autosave, reopen with the same text | Driven |
| Keep line endings, byte order mark, and newer edits during a save | Test |
| Never overwrite a file another program changed | Test, driven |
| Build with `pdflatex` and show the pages | Test, driven |
| Keep the last good pages when a build fails, and list the errors | Test, driven |
| Show them also when a paper that does not compile is opened | Test, driven |
| Compile the same text once, whoever asks first | Test, process test, driven |
| Refuse a paper that is open in another window, and say so | Driven |
| Combine edits into one waiting build; drop late results | Test |
| Select a theorem on the page and get its source | Test, driven |
| Double-click a passage to show its source | Driven |
| Place edits in text that has moved | Test, driven |
| Withhold both edits when a target changed | Test, driven |
| Undo one edit by keyboard and the rest from the response | Test, driven |
| Keep the reading position after rebuild, zoom, hide and resize | Driven |
| Zoom from 50% to 300% in any order without losing a page | Test, driven |
| Scroll through a 90-page paper at 69% to 200% | Driven |
| Run without LaTeX: editing and saving work, and the window says what to install | Driven, before Lemma became a program of its own |

### Lemma as a program of its own

| Capability | Checked by |
|---|---|
| Open, write, save, typeset and navigate with no Lemma running | Driven |
| Crash the window before the request is confirmed: Lemma corrects and compiles once, and the paper opens with one response that can be undone | Driven |
| Carry out a request once, however often it arrives | Test, process test |
| Close the window during a request and return to it from the icon | Driven |
| End Lemma during a request: the window says so, stays usable, and sends nothing by itself | Driven |
| Recognise an edit that was written but never recorded, and not repeat it | Test, process test |
| Leave an open paper alone while its window does not answer | Process test |
| Stop a request before it writes, and say what was saved when it is too late | Process test, driven |
| Quit while Lemma compiles, and leave no program running | Process test, driven |
| Keep automated tests out of your own data folder: without a folder of their own, neither the automated window nor Lemma starts | Test, process test, driven |

## Speed

Measured on 25 December 2026 with a development build, on one Windows 11 machine with 16 logical processors, before Lemma became a program of its own. Times run from the start of LaTeX until the pages are linked to their source.

| Paper | Rebuild | Of which LaTeX |
|---|---|---|
| The two-page sample | 0.22 s | most of it |
| 47 generated pages with mathematics, tables and footnotes | 0.39 s | not measured |
| 90 generated pages of plain text | 0.52 to 0.54 s (6.0 s before the text matching was rewritten) | 0.23 s |

While the 90-page paper was rebuilt, the window answered a key press within 17 ms, the same as when idle.

Later that day the 90-page paper was timed again, seven rebuilds at a time and in turns: 0.58 and 0.59 s with the earlier version, 0.59 and 0.59 s with this one. The machine was slower than before. The change did not make a measurable difference. Opening the paper again without compiling took 0.41 s.

- All three papers have no figures and few packages. No real long paper has been measured.
- The first build after opening takes longer: 0.69 s for the 90 pages.
- LaTeX runs up to four times when references change, and each run adds its full time.
- Pages are processed on half of the logical processors, so a smaller machine takes longer.
- Memory use has not been measured.

## Limitations

**Lemma**
- Both answers are scripted. No model, provider or network is involved.
- The correction is offered only for the theorem in the sample paper.
- One request at a time, and one conversation for each paper. A conversation cannot be cleared from the window.
- Text that was not saved before a crash is lost: at most what was typed since the last save, about two seconds.
- If the window hangs without ending, Lemma waits for it. It does not edit the file behind it.
- Lemma's icon may be hidden behind the **^** arrow of the taskbar. Windows decides that.
- The connection between the two programs is open to your Windows account only. Another program that runs under your account could use it to send the two scripted prompts, stop a request or quit. It cannot make Lemma run a command or write text of its choice.

**Papers**
- One file at a time. A paper that uses `\input` compiles, but only the opened file can be edited and linked to the page.
- `pdflatex` only. BibTeX and Biber are not run, so citations stay unresolved unless the bibliography is in the file.
- Files must be UTF-8.
- Builds stop after two minutes.
- A passage is not linked to its source when its length on the page times its length in the source, in characters, exceeds 40 million. This has not been seen in practice.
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
- Signing out or shutting down Windows during a request, and losing power.
- Two Windows accounts signed in at once.
- A paper on a network drive or in a synchronised folder.
