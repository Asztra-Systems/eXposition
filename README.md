# eXposition Native

A desktop application for reading and writing mathematics with an assistant. The paper, its source in LaTeX or Typst, the papers you refer to, your Lean files and a conversation with Lemma sit in one window. Lemma's edits go into the same document you type in, and each can be undone without losing your own work.

This is a from-scratch rewrite of eXposition in Rust with [Floem](https://github.com/lapce/floem) and Floem's editor.

**Status: prototype.** Projects, files, editing, saving, typesetting with bibliographies, export, selecting on the page, jumping to the source and undo are real. So is the PDF reader, which also works alone, without LaTeX, Lean or Lemma. So is the version history, which keeps earlier states of the whole project and brings them back. So are papers in Typst, whose pages follow every letter. So is help with writing: suggestions for labels and citations, going to definitions, an outline, find and replace. So is finding mathematics: a look at where a link leads, the references to a theorem, and a formula wherever it is written. So are the papers you refer to: a citation leads to its PDF, where you highlight and write notes, and a paper is added to the bibliography by its DOI or arXiv number. Some of this needs TexLab or Tinymist, which you install yourself. So is Lean: goals you can look into, messages, suggestions, completions and definitions come from the language server of your own project, and a theorem of the paper can be linked to its proof in Lean. So is Lemma, the assistant: it answers about the passage you select and everything that passage depends on, also in other files and in what you have not saved yet, and it changes the paper if you let it. You connect it to a ChatGPT plan or to a key of OpenAI or Anthropic. Everything else works without it. It was tried with stand-ins for these services only, and not with the services themselves.

- [What it does](docs/functionality.md)
- [What works, what does not, and what is untested](docs/capabilities.md)

## Requirements

- Windows 11, 64-bit. Nothing else has been tried.
- [Git](https://git-scm.com/downloads/win), [Rust](https://rustup.rs) with the MSVC toolchain, and the Visual Studio C++ build tools. `rust-toolchain.toml` selects the compiler version.
- For papers in LaTeX, a distribution: TeX Live, MiKTeX or TinyTeX. Papers with a bibliography or an index also need `latexmk`, with Perl, and `bibtex`, `biber` or `makeindex` from it. TeX Live for Windows brings Perl along. eXposition installs none of this and says what is missing. Only TeX Live 2026 was tried. The sample paper uses `amsmath`, `amssymb`, `amsthm`, `geometry`, `lmodern` and `microtype`. If `pdflatex` is not on `PATH`, set `EXPOSITION_TEX_BIN` to its folder.
- For suggestions, definitions and the outline in LaTeX files, [TexLab](https://github.com/latex-lsp/texlab/releases) 5.26.0, the version that was tried. Put `texlab.exe` in a folder on `PATH`, or set `EXPOSITION_TEXLAB` to its full path. eXposition does not install or update it. Without it, everything else works.
- For papers in Typst, nothing more: Typst 0.15.1 is built along with eXposition, see [Run](#run). Packages have to be on your computer already. To have one, compile a paper that uses it once with [Typst's own program](https://github.com/typst/typst/releases).
- For the functions and symbols of Typst in suggestions, and what they are, [Tinymist](https://github.com/Myriad-Dreamin/tinymist/releases) 0.15.14, the version that was tried. Put `tinymist.exe` in a folder on `PATH`, or set `EXPOSITION_TINYMIST` to its full path. eXposition does not install or update it. Labels, citations, the outline and references work without it.
- For Lean files, a Lake project that is ready to use: its Lean version installed with [elan](https://github.com/leanprover/elan), its packages fetched and, if it uses Mathlib, Mathlib's compiled files (`lake exe cache get`). eXposition checks this and says what is missing. It never installs, fetches or builds any of it. Everything else works without Lean.

## Run

```
git clone https://github.com/Asztra-Systems/eXposition.git
cd eXposition
cargo build
target\debug\exposition.exe
```

The first build needs the internet, because Cargo fetches the libraries. It compiles Floem and takes a few minutes. Later builds take seconds. It makes two programs, `exposition.exe` and `exposition-runtime.exe`. Start only the first. It starts the other one from the same folder when you ask Lemma something or open its settings.

For papers in Typst, build a third one once:

```
cargo build -p exposition-typst
```

It contains the compiler, so this takes some two minutes, and is needed again only when that program changes. `exposition.exe` looks for `exposition-typst.exe` in its own folder, or where `EXPOSITION_TYPST` says, and starts it with the first paper in Typst.

Lemma itself is another project and comes as a folder that is ready to use. There is no download of this folder yet. Where you have it, put it beside the programs once:

```powershell
.\packaging\windows\lemma.ps1 -From C:\path\to\lemma-full -Beside target\debug
```

This copies it to `target\debug\tools\lemma` and compares every file with what eXposition knows of it. There are two of these folders: in `full` a ChatGPT plan can pay, in `key-only` only a key. No other Lemma is ever started, also not one that you have installed. Without the folder, the window says that Lemma is missing, and all else works. [More on this](packaging/windows/README.md#lemma)

| To | Do this |
|---|---|
| Begin a paper, open a folder, or go on with one | `target\debug\exposition.exe` |
| Open a folder at once | `target\debug\exposition.exe C:\path\to\folder` |
| Open a paper, with this file as its main document | `target\debug\exposition.exe C:\path\to\paper.tex`, or `paper.typ` |
| Try the sample paper, in a new copy | `target\debug\exposition.exe --fresh-demo` |
| Open that copy as you left it | `target\debug\exposition.exe --demo` |
| Read a PDF, with nothing else open | `target\debug\exposition.exe C:\path\to\article.pdf` |
| Read a PDF beside your paper | Click it in the list of files, or press Ctrl+O and choose it from anywhere. Pull its tab to a side to have it beside your text |
| Open a Lean file without a paper | `target\debug\exposition.exe C:\path\to\project\File.lean` |
| Ask Lemma something without a project | **Ask Lemma** on the first page |
| Close the window and let Lemma finish | Close it with **×** and choose **Let it finish**. While it works without a window, an icon is in the notification area, often behind the **^** arrow. |
| Come back | Start `exposition.exe` and press **Resume**, or right-click the icon and choose **Open eXposition** |
| End all of it | **Quit eXposition** at the top right, Ctrl+Q, or the icon's menu |

Lemma also ends by itself one minute after it has nothing to do and no window is open. Quit before you run `cargo build` again, because Windows does not replace a program that is running.

Copies of the sample paper are in `%TEMP%\exposition-demo`. The conversations with Lemma and its keys, the record of its edits, the earlier versions of your projects, text that could not be saved, the typeset pages, the place where you left each PDF, the list of recent projects with what was open in them, your highlights and notes on PDFs with the links from citations to them, and your settings and layouts are in `%LOCALAPPDATA%\eXposition Native`. Set `EXPOSITION_STATE` to use another folder. To remove everything, quit and delete both folders. To go back to the usual look, layout and window only, quit and delete `preferences.json` in that folder. To remove only the earlier versions, of all projects, quit and delete `history.db` and the files whose names begin with it. To remove only the highlights, notes and links, of all projects, do the same with `references.db`. They are nowhere else, not even in the PDFs. Everything of Lemma is in the folder `lemma` there. Conversations can be deleted one by one in the window, and keys are removed in **Settings**.

eXposition compiles the papers it opens, and Lean runs code from the projects whose files you open. Open only papers and projects you trust: both run with your permissions, although shell escape is switched off for LaTeX, and settings for latexmk in the folder of a paper are not read. Typst runs no programs and reads nothing outside the project except packages and fonts. What Lemma runs is cut off from your files and the network, and it changes files only in projects that you have said you trust.

Apart from Lemma, eXposition uses the internet for one thing: when you press **Look up** to add a paper, it sends the DOI or arXiv number to Crossref, DataCite or arXiv, and nothing else. This can be switched off in Settings, under **Research**. Lemma sends your question, what you selected and what it reads for it to the provider that you chose, OpenAI or Anthropic. [What leaves your computer](docs/functionality.md#what-leaves-your-computer) has the rest.

## Write a paper of several files

1. Start `exposition.exe` and choose **New paper**. Give it a name. You get one folder with a `main.tex` in it, the place to write is selected, and the pages appear beside it.
2. Click **New folder** above the list of files and call it `chapters`. With it chosen, click **New file** and call it `first`. It becomes `first.tex`. Write a paragraph in it.
3. In `main.tex`, write `\input{chapters/first}` before `\end{document}`. The pages show the chapter.
4. Go on writing in the chapter. The paper is built again each time, although `main.tex` stays as it is. Double-click a sentence on the page: it opens the file that the sentence is in.
5. Press Ctrl+P and type part of a name to go to another file.
6. Press Ctrl+Q. Start `exposition.exe` again and press **Resume**: the same tabs are open, with the caret, the open folders and the page where they were.

A folder you already have is opened with **Open folder**. Nothing is added to it.

## Write in Typst

1. Choose **New paper**, give it a name and choose **Typst**. You get a `main.typ`, and its page beside it.
2. Type a sentence. The page follows each letter, before anything is saved.
3. Write `$ integral_0^1 x dif x = 1/2 $ <eq:line>` on a line of its own, and below it `By @eq`. The equation is in the list, with its label. Tab takes it.
4. Remove the last `$` of the equation. The last good page stays, marked as from an earlier revision, and the error leads to its line. Put the `$` back.
5. Double-click the integral on the page: the caret is at it. Rest the pointer on **Equation 1** to see where it leads.

## Go back to an earlier version

1. Open a paper and press Ctrl+Shift+H. Click **Name…** beside **Now**, call it `Before the rewrite`, and press Escape.
2. Change two files of the paper.
3. Press Ctrl+Shift+H and choose **Before the rewrite**. Its pages appear, typeset from its own files. **Compare with now** puts today's beside them.
4. Choose **Files**, then one of the two files, then **Restore file…**. You see what is replaced before anything is written. The other file stays as it is.
5. Choose the newest **Before restore** and **Restore version…**: your changes are back.

Text that you delete from a project stays in its history for a while. [What it does](docs/functionality.md#where-it-is-and-how-much-is-kept) says for how long, and how to be rid of it.

## Write with references

In a LaTeX paper with a few labelled theorems:

1. Type `\ref{` and a word from the title of a theorem. The list shows its label, its number and its title. Tab takes it.
2. Press F12 on it. The theorem opens, in whatever file it is. Ctrl+Enter shows it on the page, and Alt+Left brings you back.
3. Type `\begin{proof}` and press Enter. The end is there, and the caret is between the two.
4. Press Ctrl+Shift+O for the outline of the whole paper, and Ctrl+Shift+F to find a phrase in all files.
5. Select a word with Ctrl+D, press Ctrl+D again for the next one, and type. Escape returns to one caret.

All keys are in [What it does](docs/functionality.md#writing).

## Find your way in a long paper

In a paper with `hyperref` and a few references:

1. Rest the pointer on a reference in the pages. The theorem it names appears beside it, and the page stays where it is. Ctrl+L does the same from the keyboard.
2. Right-click the reference and choose **Find references**. Every `\ref`, `\cref` or similar command that names the theorem is listed, also in chapters that are not open. The arrow keys show each on its page, Enter goes there, and Alt+Left comes back.
3. Press Ctrl+T and type a number or a word of a title to find a statement.
4. Right-click a formula on the page and choose **Find this formula**. It is found also where it is typed with other spaces or braces.

[What it does](docs/functionality.md#finding-mathematics-in-a-paper) says what counts as the same formula.

## Cite and annotate

In a LaTeX or Typst paper with a bibliography, and the PDF of something it cites:

1. Put the caret into a citation and press Ctrl+F12. The first time, choose the PDF. It opens beside your text, and from now on this citation leads there.
2. Drag across a proof and press Ctrl+Shift+N. The passage is highlighted, and you can write. Escape closes the note, which is saved.
3. Click the arrow at the right end of the tabs. You are back where you were writing. Ctrl+F12 opens the paper again at the page you left.
4. Press Ctrl+Shift+C where you want to cite something else, and type an author, a word of the title or a year. Enter writes the citation.
5. For a paper that is not in your bibliography, type its DOI or arXiv number there instead, such as `arXiv:math/0211159`. You see the entry and the file it goes into before anything is written. **Add and cite** does both, and Ctrl+Z takes back one at a time.

The PDF stays as it is, to the byte. [What it does](docs/functionality.md#papers-you-refer-to) says what happens when it is replaced by another version.

## Ask Lemma about a theorem

Connect it first: press **Ctrl+,**, go to **Lemma**, and choose **Continue with ChatGPT** or save a key. What you ask is charged to that plan or key.

1. Start with `--fresh-demo`. Drag across Theorem 4 on page 2, or select it in the source.
2. Type **Is this correct?** below the source and press Enter. Lemma gets the theorem as it reads now and is told where its definitions are. Nothing is changed.
3. Open a definition in another file, or further up, change it without saving, and ask **And with this definition?**
4. Ask **Correct it.** The window asks whether you trust this project. Choose **Allow changes**. The change is listed below the answer. Click it to see it in the text.
5. Type a sentence elsewhere, and press **Undo** in that list. Only Lemma's change goes.

With a PDF in the folder of your project, ask about it without opening it. Lemma looks for the page, and its answer leads there with a click. For a file from elsewhere press **+** beside the message, or drop it there from File Explorer. **Split right**, below **New conversation**, puts a second conversation beside the first.

Words that a model writes differ each time. [What it does](docs/functionality.md#lemma) has the rest: papers, attached files, limits, programs, what they need to be set up, figures, checks, helpers and public search.

## Look around

### See a mathematical conversation

This shows how long answers look. It is prepared, exists in development builds only, and asks nothing of Lemma.

```
target\debug\exposition.exe --conversation-demo
```

1. Type something to Lemma and do not send it. Then click **Long** in the row marked **Demo**.
2. When the figure is there, drag **Terms** to 4 and click the button at its upper right. Press Escape: the figure still shows 4 terms, and what you typed is still there.
3. Click **Replay**, then **TeX** beside the equation, then **Copy** above the code.
4. Click Lemma's mark.

### Arrange the window

1. Press Ctrl+B, Ctrl+J and Ctrl+M to put away the files, Lemma and the typeset paper. Only the source is left. The same keys, or the buttons at the top right, bring each one back as it was.
2. Drag the borders between them. The arrangement belongs to this paper and is there again the next time you open it. **View**, then **Reset Layout**, returns to the usual one.
3. Press Ctrl+, for Settings. Choose the light theme or a larger text size, then press Escape and go on typing where you were.
4. F6 goes from one part of the window to the next, and Shift+F6 back.

### Read a paper

Open any PDF with links, such as an article made with LaTeX and `hyperref`.

1. Click a reference to a theorem or an equation. The line it leads to lights up for a moment. Look around there, then press Alt+Left: the page is back where it was, to the pixel. Alt+Right goes there again.
2. Press Ctrl+F and type a phrase. Enter goes to the next match, Shift+Enter to the one before, Escape closes the search. Alt+Left returns to where you began.
3. Hold Ctrl and turn the wheel to zoom at the pointer. Click the percentage for the layouts: one page after another, single pages, or two side by side.
4. Press F11 for the whole screen. Its controls appear when the pointer is at the top. Escape leaves it, and you are on the page you reached.
5. Close the window and open the PDF again. It is where you left it.

All keys are in [What it does](docs/functionality.md#reading).

### Finish a paper

Open the folder of a paper with a bibliography.

1. Click **Built** above the pages. The menu says what is unresolved, if anything, and has the compilers, **Recompile from scratch** and the exports.
2. Type `\cite{` with a key that does not exist, and wait a moment. **1 unresolved** appears. A click on it names the citation, and a click on that leads to its line.
3. Choose **Export PDF…**. Since a citation is unresolved, you are asked first.
4. Undo the change, and choose **Export LaTeX source…**. The archive holds what the paper needs and nothing else.

### Prove something

Put a paper in the folder of a Lake project, or open a paper that is there, and click a `.lean` file in the list of files.

1. The first Lean file starts Lean. With Mathlib that takes several seconds, and up to a minute after the computer was started.
2. Put the caret into a proof. InfoView, below the source, shows the hypotheses and goals there. Your paper on the right stays where it is.
3. Type `\alpha`, `\le` or `\R` and a space for a symbol. Suggestions open as you type: Enter takes one, Escape closes them.
4. Rest the pointer on a name to see its type. F12 or Ctrl+click opens its definition, and Alt+Left brings you back.
5. Click any part of a goal to see its type and where it is defined. Ctrl+Shift+P keeps a goal in view while you work elsewhere.
6. Where Lean says **Try this**, press Ctrl+. in that line and take what it suggests with Enter. One Ctrl+Z takes it back.
7. In the paper, right-click a labelled theorem, choose **Link Lean proof…** and then the declaration. Ctrl+Shift+L goes there and back. The link follows the theorem when you move it and its number changes.
8. Ask Lemma about the goal at the caret. While the server runs, it can read the goal and Lean's messages. Your caret, your files and InfoView stay as they are.

### Lose the window

Ask Lemma for something long and end `exposition.exe` in the Task Manager while it works. Start it again and open the paper: the question is in its conversation, paused, with **Go on**. If it was changing the paper at that moment, the file is compared with what was written down, and the change is there once or not at all.

## Develop

| Crate | Contents |
|---|---|
| `exposition-app` | The window, the projects and their files, the PDF reader, the live documents, autosave, the views for Lean, and the conversation with Lemma: what it is told, and every change that it makes. Builds `exposition.exe`. |
| `exposition-lemma` | The process between the window and Lemma: it starts Lemma, passes on what it says, outlives the window, and owns the tray icon. It knows no provider and no prompt. Builds `exposition-runtime.exe`. Lemma itself is not in this repository. |
| `exposition-workspace` | What both need: files, folders and what may be done with them, revisions and proposed edits, the shared record, highlights and notes, bibliographies and the questions to Crossref, DataCite and arXiv, LaTeX builds, the mapping between pages and source, the messages between the two, which Lemma may be started, what it may be told of a paper and the record of its changes, and the clients of `exposition-typst`, TexLab, Tinymist and Lean's language server, which only the window uses. No interface code. |
| `xvc-base`, from [XVC Core](https://github.com/Asztra-Systems/XVC-Core) | What this program shares with Xvibecode and needs no window: a file is replaced whole, and never by a program that has not seen what is in it. What is deleted can be restored from the Recycle Bin, or it stays. Compilers and language servers end with the program that started them. |
| `xvc-core`, also there | What both windows have in common, on Floem: how the window starts and which way to the graphics card it takes, its edges and its three buttons, the colours, the font and the icons that both draw, buttons, menus and the grips between parts, and the tabs with their places beside each other. It knows nothing of papers. |
| `exposition-typst` | The Typst compiler as a program of its own. It gets the texts and returns pages, where each letter on them comes from, and what is wrong. Builds `exposition-typst.exe`. The others do not depend on it, so its 300 crates are not built or linked with them. |

```
cargo check --workspace --all-targets
cargo build -p exposition-typst
cargo test --workspace
```

The two shared crates come from [XVC Core](https://github.com/Asztra-Systems/XVC-Core), at the commit that `Cargo.toml` names, and have their tests there.

The tests that compile a paper need `pdflatex`, and those with a bibliography latexmk, BibTeX and Biber. On a machine without LaTeX they pass without checking anything. Those for Typst fail if `exposition-typst` was not built, since `cargo test` does not build it for them. The test `prerequisites` prints what was found and what is therefore not checked, and fails if `exposition-typst` is missing or older than its source. Look at its lines before you trust a run. The test against a real Lean server passes without checking anything unless `EXPOSITION_LEAN_PROJECT` names a project that is ready and has Mathlib. It works on a file that it never writes to disk:

```powershell
$env:EXPOSITION_LEAN_PROJECT = "C:\path\to\project"
cargo test -p exposition-workspace --test lean
```

The tests of the runtime use a small stand-in for Lemma, `examples/stand_in.rs`. One test uses the real one. It needs no account, no network and no model, and runs only when it is asked for:

```powershell
$env:EXPOSITION_TEST_PACKAGE = "C:\path\to\folder"   # with exposition-runtime.exe and tools\lemma
cargo test -p exposition-lemma --test packaged -- --ignored
```

The `automation` feature of `exposition-app` serves the window to a local driver on a loopback port, for development only. It is off by default. Turning it on or off rebuilds Floem, which takes about a minute.

Tests never use your own `%LOCALAPPDATA%\eXposition Native`. A desktop built with `automation` does not start unless `EXPOSITION_STATE` names a folder, and neither does `exposition-runtime.exe`, which gets the folder from the desktop. Only the normal desktop falls back to yours.

Tests also keep to a folder that may be thrown away. A desktop built with `automation` does not start unless `EXPOSITION_TEST_ROOT` names one, and writes, moves and deletes nothing outside it. It has a Documents folder and a recycle bin of its own there. The `exposition-runtime.exe` that is built with it asks for the same folder, which it gets from the desktop. Everything in `cargo test` works in folders that it makes among the temporary files, and is kept there in the same way.

`cargo test` leaves such an `exposition.exe` and `exposition-runtime.exe` in `target\debug`. Run `cargo build` before you start the window again.

To make a folder with the three programs, Lemma and all licenses, for private tests, see [packaging](packaging/windows/README.md).

## Copyright and licenses

Copyright 2026 Danny Phung. An Asztra Systems project.

There is no license for eXposition as a whole. What comes from others keeps its own: the two crates of XVC Core are under the Apache License 2.0, and the font, the icons, the table of Lean's abbreviations and the libraries have theirs. The [third-party notices](THIRD-PARTY-NOTICES.md) list them.
