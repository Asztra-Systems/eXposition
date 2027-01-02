# The portable folder for Windows

`build.ps1` builds the release for x64, gathers the licenses of everything in it, and puts both into a new folder below `target\portable`, with Lemma in `tools\lemma`. There is no setup program, and nothing is signed.

```powershell
.\packaging\windows\build.ps1 -Lemma D:\lemma-full
.\packaging\windows\build.ps1 -Lemma D:\lemma-full -Zip
.\packaging\windows\build.ps1 -Lemma D:\lemma-full -TargetDir D:\build -OutDir D:\portable
```

It needs what an ordinary build needs, Git, and a folder with Lemma (see below). If PowerShell does not run scripts, begin with `powershell -ExecutionPolicy Bypass -File`.

The result is `target\portable\eXposition-<version>-<time>\eXposition`: the three programs, `README.txt`, the notices, the folders `licenses` and `tools\lemma`, and `MANIFEST.txt` with the SHA-256 and size of every file, the commit and the compiler. With `-Zip` there is an archive beside it, if everything in the source is committed. It has `private-review` in its name until it is decided how one of the fonts in `exposition-typst.exe` may be passed on.

If something is wrong, the script stops, says what, and leaves what it has in a folder that ends with `-FAILED`. Do not pass that on.

## Lemma

The assistant is a project of its own, and nothing of it is built here. Its `packaging\windows\host.ps1` makes the folder that goes to `tools\lemma`. `crates\exposition-workspace\src\lemma\trusted.json` names the ones that eXposition works with: the one where a ChatGPT plan can pay (`full`), and the one without that (`key-only`). The programs start no other, wherever it is, and need none of Lemma's source, nothing on the `PATH` and no Lemma that is installed on the computer.

For an ordinary build, put it beside the programs once:

```powershell
.\packaging\windows\lemma.ps1 -From D:\lemma-full -Beside target\debug
```

`lemma.ps1` compares the version, the platform, the protocol, the forms of what Lemma saves, and the size and SHA-256 of every file, before and after it copies them. One that was there stays until the new one is complete. If Lemma is running there, nothing is changed.

To move to another version of Lemma, add what its `manifest.json` says to `trusted.json`, with the SHA-256 of `manifest.json` itself and of `lemma.exe`, and run the tests. What a newer Lemma has saved may not be readable for an older one. `state_formats` says so.

## What it checks

- The programs are not built for tests, with the features `disposable` or `automation`.
- They bring the C runtime with them.
- Every Rust library has the text of its license here. Most bring it along. Some have further texts deeper in them, and some have none: both are listed at the top of `build.ps1`, and what no library brings is in `licenses` beside it, with its source and version in the first line. A library that is new and brings no text stops the build, and so does a text about a version that is not used any more.
- Exactly the files that the script names are in the folder, and in `tools\lemma` exactly those in Lemma's own list.
- Nothing in it names this computer. `scan.ps1` looks for folders, names, mail addresses, links to sessions, private notes and keys, in the programs too. The addresses of authors in the licenses are listed and stay, and so do those in the Python that comes with Lemma. It can be used alone: `.\packaging\windows\scan.ps1 -Path FOLDER`. It does not see what is compressed inside a program.

## After a change of dependencies

Look through `licenses\Rust-crates.txt` in the result for a license that is new, and through the new library for texts about fonts, tables or code of others in it. The script does not know those before they are in its list. The fixed texts are about what Typst's crates have inside them: its own notices, the patterns for hyphenation, the definitions for coloring code, and the authors of the styles for citations.
