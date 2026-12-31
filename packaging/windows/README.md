# The portable folder for Windows

`build.ps1` builds the release for x64, gathers the licenses of everything in it, and puts both into a new folder below `target\portable`. There is no setup program, and nothing is signed.

```powershell
.\packaging\windows\build.ps1
.\packaging\windows\build.ps1 -Zip
.\packaging\windows\build.ps1 -TargetDir D:\build -OutDir D:\portable
```

It needs what an ordinary build needs, and Git. If PowerShell does not run scripts, begin with `powershell -ExecutionPolicy Bypass -File`.

The result is `target\portable\eXposition-<version>-<time>\eXposition`: the three programs, `README.txt`, the notices, the folder `licenses`, and `MANIFEST.txt` with the SHA-256 and size of every file, the commit and the compiler. With `-Zip` there is an archive beside it, if everything in the source is committed. It has `private-review` in its name until it is decided how one of the fonts in `exposition-typst.exe` may be passed on.

If something is wrong, the script stops, says what, and leaves what it has in a folder that ends with `-FAILED`. Do not pass that on.

## What it checks

- The programs are not built for tests, with the features `disposable` or `automation`.
- They bring the C runtime with them.
- Every Rust library has the text of its license here. Most bring it along. Some have further texts deeper in them, and some have none: both are listed at the top of `build.ps1`, and what no library brings is in `licenses` beside it, with its source and version in the first line. A library that is new and brings no text stops the build, and so does a text about a version that is not used any more.
- Exactly the files that the script names are in the folder.
- Nothing in it names this computer. `scan.ps1` looks for folders, names, mail addresses, links to sessions, private notes and keys, in the programs too. The addresses of authors in the licenses are listed and stay. It can be used alone: `.\packaging\windows\scan.ps1 -Path FOLDER`. It does not see what is compressed inside a program.

## After a change of dependencies

Look through `licenses\Rust-crates.txt` in the result for a license that is new, and through the new library for texts about fonts, tables or code of others in it. The script does not know those before they are in its list. The fixed texts are about what Typst's crates have inside them: its own notices, the patterns for hyphenation, the definitions for coloring code, and the authors of the styles for citations.
