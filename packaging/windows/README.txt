eXposition for Windows x64: a private test build
================================================

eXposition is a desktop application for reading and writing mathematics: a paper in LaTeX or Typst, its pages, the
papers it refers to, Lean files, and a conversation with Lemma, its assistant. It is a prototype.

This is an unsigned build for private tests. It is not a release. Windows may warn before it starts it. MANIFEST.txt says
which source it was built from and has the SHA-256 of every file here. Do not pass this folder on.

Start
-----
1. Extract the whole folder to a place where you may write. Do not start it from inside a ZIP archive.
2. Start exposition.exe.

Keep exposition.exe, exposition-runtime.exe, exposition-typst.exe and the folder "tools" together in one folder, under
these names. The first starts the others when it needs them. Nothing is installed, and no administrator rights are needed. Windows 11, 64-bit, is the
only one it was tried on.

Lemma
-----
Lemma sends nothing to anybody before you ask it something, sign in or have it fetch a tool. To answer, it needs a way
to pay, in Settings under Lemma: a key of OpenAI or of Anthropic, or, if this build allows it, a ChatGPT plan. Every
question costs what that provider charges. Your question, what you selected and what Lemma reads of the open project
go to that provider. So far it was tried with stand-ins for these providers only.

What is not included
--------------------
- For papers in LaTeX: a TeX distribution, such as TeX Live, MiKTeX or TinyTeX.
- For more suggestions in LaTeX and Typst files: TexLab and Tinymist.
- For Lean files: Lean, installed with elan, and a project that is ready to use.

eXposition uses what it finds of these, and says what is missing. Papers in Typst need nothing more, except the packages
that they use. eXposition compiles the papers it opens, and Lean runs code of the projects it opens. Open only those you
trust.

Where your data is
------------------
Your papers stay where you put them. The history of versions, notes and highlights, conversations, text that could not be
saved, and settings are in

    %LOCALAPPDATA%\eXposition Native

and copies of the sample paper in %TEMP%\exposition-demo. Another copy of eXposition uses the same folders.

Lemma has the folder "lemma" there. Conversations are in it as text, for whoever can read your files. Keys and sign-ins
are in it as well, encrypted by Windows for your account.

To replace this build, choose "Quit eXposition" at the top right. That ends Lemma as well, which can go on without a
window. Then delete this folder and extract the new one. To remove it for good, first remove your keys and sign out in
Settings under Lemma, then quit, and delete both folders.

Copyright 2026 Danny Phung. An Asztra Systems project.
The works of others in the three programs are listed in THIRD-PARTY-NOTICES.md, and the texts of their licenses are in
the folder "licenses".
