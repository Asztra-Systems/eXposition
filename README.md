# eXposition Native

A desktop application for writing mathematics with an assistant. The paper, its LaTeX source and a conversation with Lemma sit in one window. Lemma's edits go into the same document you type in, and each can be undone without losing your own work.

This is a from-scratch rewrite of eXposition in Rust with [Floem](https://github.com/lapce/floem) and Floem's editor.

**Status: first prototype.** Editing, saving, typesetting, selecting on the page, jumping to the source and undo are real. Lemma is not: its two answers are scripted, and the window says so. No AI provider is connected, and no API key is needed.

- [What it does](docs/functionality.md)
- [What works, what does not, and what is untested](docs/capabilities.md)

## Requirements

- Windows 11, 64-bit. Nothing else has been tried.
- [Rust](https://rustup.rs) with the MSVC toolchain, and the Visual Studio C++ build tools. `rust-toolchain.toml` selects the compiler version.
- A LaTeX distribution with `pdflatex`: TeX Live, MiKTeX or TinyTeX. The sample paper uses `amsmath`, `amssymb`, `amsthm`, `geometry`, `lmodern` and `microtype`. If `pdflatex` is not on `PATH`, set `EXPOSITION_TEX_BIN` to its folder.

## Run

```
cargo run -p exposition-app
```

The first build compiles Floem and takes a few minutes. Later builds take seconds.

Without an argument, this opens a fresh copy of the sample paper in `%TEMP%\exposition-demo`. Earlier copies stay there. To open your own work, name a paper or its folder:

```
cargo run -p exposition-app -- C:\path\to\paper.tex
```

eXposition compiles the papers it opens. Open only papers you trust: `pdflatex` runs with your permissions, although shell escape is switched off.

## Try the demo

1. Click **×** above the source to hide it. On page 2, drag across Theorem 4, choose **Is this true?** and press Enter.
2. Click **Hold edits** and send **Add the missing hypothesis and correct the proof.** Double-click the sentence above the theorem on the page to open its source, and type another sentence after it.
3. Click **Release edits**. Both edits land on the shifted text.
4. Hide the source again and double-click the theorem on the page. Its source opens, highlighted.
5. Press Ctrl+Z: only the proof goes back. Click **Undo remaining changes**: only the statement goes back.

To start over, close the window and run the command again.

## Develop

| Crate | Contents |
|---|---|
| `exposition-app` | The window, the live document, autosave, and the scripted Lemma. Builds `exposition.exe`. |
| `exposition-workspace` | Files, revisions and proposed edits, the build queue, LaTeX builds, and the mapping between pages and source. No interface code. |

```
cargo check --workspace --all-targets
cargo test --workspace
```

Four of the tests compile the sample paper with `pdflatex`. On a machine without LaTeX they pass without checking anything.

The `automation` feature serves the window to a local driver on a loopback port, for development only. It is off by default. Turning it on or off rebuilds Floem, which takes about a minute.

## Third-party material

The interface font is IBM Plex Sans under another name (SIL Open Font License 1.1). Icons come from Lucide (ISC) and Material Icon Theme (MIT). The licence texts are beside the files in `crates/exposition-app/assets`.
