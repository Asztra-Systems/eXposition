# Capabilities and limitations

What works in the prototype, how it was checked, and what has not been tried. For how each part behaves, see [functionality.md](functionality.md).

"Test" means `cargo test` covers it. "Process test" means `cargo test` runs the real `exposition-runtime.exe` with a stand-in for the window and one for Lemma. "Package test" means the same with the Lemma that comes along, without an account or a network; it runs only when it is asked for. "Driven" means it was exercised in the running application on Windows 11, by a script that clicks, drags and types, with the file on disk compared afterwards. "Ordinary build" means the same without the support for scripts built in. Where a question to Lemma was driven, the service behind it was a stand-in on the same computer that answers by rules. No question has been put to OpenAI or Anthropic, and nobody has signed in there.

## Works

| Capability | Checked by |
|---|---|
| Edit, autosave, reopen with the same text | Driven |
| Keep line endings, byte order mark, and newer edits during a save | Test |
| Never overwrite a file another program changed | Test, driven |
| Keep the version of a program that writes the file in the middle of a save | Test |
| Wait for a program that holds the file for a moment, and keep the attributes and other streams of the file | Test |
| Before closing, quitting or leaving a project, name in one question every file, PDF with a note and message to Lemma that would be lost | Test |
| Discard nothing on a second or third request to close, or on a double-click on the button | Test |
| Save what can be saved by the time of the answer, and ask again about what was not named, also about what was typed while Lemma ended | Test |
| When the next project cannot be opened after all, or a file goes along to it, discard nothing that stays open | Test |
| Keep the window open while a restore writes files, or while a form is open and something else is not saved | Test |
| Build with pdfLaTeX, XeLaTeX or LuaLaTeX and show the pages | Test, driven |
| Keep the last good pages when a build fails, and list the errors | Test, driven |
| Show them also when a paper that does not compile is opened | Test, driven |
| Compile the same text once, whoever asks first | Test, process test, driven |
| Refuse a paper that is open in another window, and say so | Test, driven |
| Combine edits into one waiting build; drop late results | Test |
| Select a theorem on the page and get its source | Test, driven |
| Double-click a passage to show its source | Driven |
| Place edits in text that has moved | Test, driven |
| Withhold both edits when a target changed | Test, driven |
| Undo one edit by keyboard and the rest from the response | Test, driven |
| Type while Lemma's edits arrive, then undo and redo your words and each edit apart from one another | Test, driven |
| Reverse a response, or what undo left of it, in one step that can itself be undone; keep your words and passages you edited since | Test, driven |
| Keep the caret in the text when a button is clicked | Test, driven |
| Keep the reading position after rebuild, zoom, hide and resize | Driven |
| Run without LaTeX: editing and saving work, and the window says what to install | Driven |
| One undo for what was typed in one place, also in the paper's source | Test, driven |
| Keep caret and scroll position of an editor that is out of sight | Driven |
| Leave the text of the source where it is while typing, however far down in a long paper | Test, driven |
| Keep the line at the top of a source, and the caret in sight, when its place gets wider, narrower, higher or lower, also behind another tab, and go back to the same picture with the first size | Test |

### Projects and files

Checked with small manuscripts of three to five files, two of them with the same name, and with a generated project of 5,001 LaTeX files beside 20,000 excluded ones.

| Capability | Checked by |
|---|---|
| Start without a project, compile nothing, and start neither Lean nor Lemma | Test, driven |
| Make a paper in a folder of its own; change nothing if the name is taken or not allowed | Test, driven |
| Open a folder with a paper, with notes only, or with nothing in it, and add nothing to it | Test, driven |
| Ask for the main document when there are several, keep the choice, and never replace one that is gone or cannot be read | Test, driven |
| Build the paper after an edit in a chapter, with `main.tex` unchanged to the byte: one build for one edit | Test, driven, by the record of what was started |
| Build nothing for another tab, or for a note that the paper does not use | Test, driven |
| Double-click the same sentence on two pages and get the right one of two `proof.tex` | Test, driven |
| Follow a place through edits of its own file only, and say why when there is no certain place | Test, driven |
| Never show or use again a build whose files changed while it ran, traded places, or came while they were missed | Test, with files changed while LaTeX was kept busy |
| Lead from an error to the file and line | Test, driven |
| The same after lines were put above it | Test |
| Keep the last good pages through a broken chapter and a renamed folder, and show the new ones after the repair | Driven |
| Rename and move files and folders, also with something open and unsaved in them, with nothing written to the old path later | Test, driven |
| Refuse names that are taken, not allowed by Windows or outside the project | Test, driven |
| Leave a file alone that another program or another window holds | Test, driven |
| Delete to the Recycle Bin after a question, files and folders | Driven with the real bin, before the check of the result was added. Since then test and driven, with a stand-in, and once with the real bin: one text file, which Windows restored with the same contents and the same time of its last change |
| Leave alone what cannot certainly be restored: no bin, a bin that is off, too small or too full, a network folder, a path that is too long, or anything that cannot be measured | Test of each decision, with results as Windows would give them. A network path without a bin: tried with Windows itself, for a file and a folder |
| Call something deleted only if Windows names it in the bin; say so if it is gone and not there | Test |
| Keep text, caret, undo and redo of an open file through a new name, another folder, or a deletion that is refused, and save to the new place | Test, driven |
| Drag files and folders to another folder of the list, or copy them with Ctrl. A closed folder opens under the pointer, and Escape ends it | Test, by hand |
| Copy files and folders from File Explorer into a folder of the project | Test, by hand |
| Ask when a name is taken, and never replace anything, also when the name is taken at the last moment | Test, by hand |
| Drag an open chapter with changes that are not saved: they go along, and the next save is at the new place | Test, by hand |
| Ask before the undo history of a file is lost by a rename or a move | Test, driven |
| Keep what is typed in a file while it is being deleted, and write the file again only when told to | Test, with a stand-in for the bin |
| Bring the table of contents up to date in the same build that changes a heading or its page | Test, driven |
| Lead from each of 168 sentences in a manuscript of 106 pages and 26 files to the right file, seven of them called `proof.tex`, and back | Test with that manuscript |
| Show the final text of every chapter after twelve quick edits in three of them | Driven |
| Open a project of several files again from the icon, with its tabs, page and conversation, and compile nothing | Driven |
| Show links to other folders without entering or changing them | Test, driven |
| Follow what another program writes into an open file when the window is used again, without writing anything, with the caret and the view at their text; ask if something in it is not saved | Test; the question also driven |
| The same for an open Lean file, and for a file whose lines end otherwise afterwards | Test |
| Say that an open file is gone, write it again only when told to, and never over one that came back; close it or restore it from the history if nothing in it was unsaved | Test |
| Keep your text against a version that is no UTF-8 | Test |
| Try a save again that failed, without a word from you | Test |
| Keep text that cannot be saved, offer it when the file is opened again, and take the offer along when the file is renamed or moved here, Lean files too | Test |
| Find files by name and path | Test, driven |
| Come back to the same tabs, caret, folders, layout and page, without compiling again | Test, driven |
| Keep two projects apart; ask before a message to Lemma is left behind | Test, driven |
| Find a project that was moved, or take it off the list | Driven |

### Version history

Checked with a manuscript of four files, the sample paper, and a small Lean project without a paper. "Simulated" means that the failure was brought about on purpose: a trigger in the database that refuses to write, or the window ended by force while a restore was held after its first file.

| Capability | Checked by |
|---|---|
| Keep the project as it was found before the first write, and one version for each stretch of writing | Test, driven |
| Give Lemma's edit a version of its own, after one with what you typed before it | Test, driven |
| Do the same when no window is open | Process test |
| Tell you, Lemma and other programs apart, and say Unknown after a gap | Test, driven |
| Name a version, rename it, remove the name; a second name for the same state does not replace the first | Test; naming driven |
| Look at a version, compare it and copy from it: same files to the byte, tabs, unsent message, hidden source and page 4 at 80% afterwards | Test, driven |
| Typeset a version from its own files, with the figure and bibliography it had; name what is missing and not take it from today | Test |
| Show the files and the reason when LaTeX is missing or the source is broken | Test; without LaTeX driven |
| Keep a compiled PDF byte for byte through a restart; keep none unless asked | Test, driven |
| Restore one file, go back after a restart, and restore the whole project, each with one build | Test, driven, by the hashes of all files |
| Restore into an open file as one step for undo | Test |
| Leave an open file, the paper and the message to Lemma as they are when the restored file is no UTF-8, and say so | Test |
| Leave files alone that were made later, and offer a new folder | Test, driven |
| Refuse when a file changed after the question, and ask again with the new list | Test |
| Restore nothing while Lemma works; wait or stop it | Test, driven |
| Say what was cut short after the window ended in the middle of a restore; go back, or do it again | Test, driven (simulated) |
| Say so if a file cannot be read then, and keep what is needed to go back until it can | Test, driven with a file that another program held |
| Have the record of a restore on the disk before the first file is replaced | Test that goes on with only what Windows was told to write to the disk |
| Not take a file for deleted that another program holds for a moment | Test |
| Never show the pages or notes of one version for another, also when both have the same files or belong to two projects | Test |
| Stop typesetting a version when another is chosen or the history is closed, with the live pages untouched | Test, driven with a slow bibliography |
| Go on editing and saving when the history cannot be written, say so once, and refuse to restore | Test, driven (simulated) |
| Thin out by age and stay below the ceiling, keeping what has a name, the newest and what a restore replaced | Test with a clock that is set |
| Work with a project that has no paper | Test, driven |
| Reach everything in the history with Tab and the arrow keys | Driven |

### Typesetting and export

Checked with generated papers: 90 pages of text; 100 pages with 400 displayed formulas and TikZ figures; a manuscript of several files; and two with 200 citations each, one for BibTeX and one for Biber. All with TeX Live 2026 as TinyTeX installs it. The ordinary build was tried with small papers of several files, also with spaces and accents in the names of folders, chapters and figures.

| Capability | Checked by |
|---|---|
| Resolve references, citations and lists in one build, with each compiler | Test; pdfLaTeX and XeLaTeX also driven |
| Run BibTeX or Biber when a citation or the bibliography changed, and only LaTeX for other edits | Test, driven, by the record of what was started |
| Build again when a bibliography, a chapter or a figure changed, or one that was missed has come | Test, driven |
| Change between ways to cite, and between BibTeX and Biber, without help | Test |
| Use fonts of Windows with XeLaTeX and LuaLaTeX, and leave them out of the archive | Test |
| Keep the compiler chosen for a paper, or take the one that the document names | Test, driven |
| Compile only when asked, with the pages marked as out of date meanwhile | Test, driven |
| Stop a document that never ends, and leave no program running | Test, driven |
| Discard overlapping builds and show the newest text, also with Biber | Test, driven |
| Save while LaTeX runs, although it keeps the main document open | Test, ordinary build |
| Say what is unresolved, and lead to its place, also in files with spaces in their names | Test, driven |
| Lead from an error in a bibliography to its line | Test |
| Offer the compiler that a package asks for | Test, driven |
| Export the pages, and never older ones without a question: right after typing, during a build, after one that failed or was stopped, and after changes in another program | Test, driven, with the dialog of Windows |
| Export the sources: the archive compiles in an empty folder, with the same text on the pages | Test, driven, with five papers |
| Leave out data, hidden and generated files, and name what lies outside the project, your own LaTeX packages among it | Test, ordinary build |
| Go on without latexmk, Biber or MakeIndex, and say what is left out | Test, with a folder that lacks them |
| Start no program and read no settings of latexmk or Biber that lie in the folder of a paper | Tried with planted ones |
| Show the PDF in File Explorer | Ordinary build |
| Print by way of a PDF program that has no command for it: the pages open there | Ordinary build, with Chrome; nothing was printed |
| Change compilers and compile again many times without leaving more files | Test, ordinary build |
| Leave no LaTeX running when the window is ended from outside, and build again after it | Ordinary build |

### Writing LaTeX

Checked with TexLab 5.26.0, with two small papers (five and three files) and, for speed, with a generated one of 41 files and 1,000 theorems. "Driven" was the real window with the real TexLab.

| Capability | Checked by |
|---|---|
| Suggest labels with their title and number, citations with their reference, commands, environments and files | Driven |
| Show no number that the text has overtaken, and the new ones after the next good build | Test of the rule, driven |
| End an environment that was begun, once, and never one whose end is there | Test, driven |
| Pairs of brackets, stepping over them, half-open intervals | Test of the rules, driven |
| One undo for each of these, with the caret back where it was | Test of the place, driven |
| Select the same word several times and write in all places, undone step by step | Driven |
| Go to the definition, list uses, go back; two documents that share a chapter | Test of the choice, driven |
| Drop late answers after typing, Escape, another tab, another project, or another search that was opened | Driven, with a TexLab that was made to answer 1.5 s late |
| Show a line in the typeset paper with the zoom kept | Driven |
| Outline over several files | Test, driven |
| Find and replace with groups, Unicode, both line endings, matches of no length | Test, driven |
| Find in the project, with unsaved text | Test, driven |
| Underline an undefined reference, a label that is there twice and an environment with the wrong end, and stop when it is repaired | Driven |
| Names after characters outside the basic plane, and a command at the end of a file without a last line ending | Driven |
| Go on without TexLab, or after it was ended during a request; Retry with the text as it is | Driven |
| Leave no TexLab running after the window was closed or ended by force | Driven |
| Rename and delete folders while TexLab watches them | Driven |

### Typst

Checked with Typst 0.15.1 and Tinymist 0.15.14, a paper of three chapters with a figure and a bibliography, a new paper, and generated papers of 10, 200 and 300 pages. "Thesis" means a finished master's thesis of 99 pages by someone else, in 44 Typst files with eight packages, among them CeTZ, Diagraph, Codly and Glossarium. "By hand" means with the real mouse, moved by a script.

| Capability | Checked by |
|---|---|
| Show the text on the screen and not that of the disk, also right after opening, with two changed chapters, and after the compiler was ended from outside | Test, driven: five new windows, each typed into before the first pages were there |
| Follow each letter in a paper of 10 pages. In 200 and 300, leave out what is overtaken and end with the newest | Driven, ordinary build |
| Keep the last good pages while the text cannot be typeset, mark them, underline the place, and go on after the repair | Test, driven, ordinary build |
| Show at once that the pages are older, without moving anything, and say it in words after a pause of 0.7 s or after three seconds of typing | Test, driven, in both themes and a narrow window |
| Finish a paper that takes longer than ten seconds while someone types: 16 s each time, 145 letters, new pages about every 26 s | Test, driven |
| Lead from a double-click to the letter, in its own chapter: 64 places at four sizes and in all four layouts, with the same sentence in two chapters and a character outside the basic plane before it | Test |
| Never lead to text that has moved under the pointer: 30 double-clicks on a target of a 300-page paper while it went to another page, with other text in its old place. One of the first 15 went wrong, which was repaired; none of the 15 after it did | Test, driven |
| Leave the caret where it is, and say why, if there is no certain place | Test |
| Bring the source back from behind Lemma with a double-click, at the place | Ordinary build, by hand |
| Show a line of the source on the page | Test, driven |
| Preview of references, citations and figures; follow and return | Driven, ordinary build |
| Suggest labels and entries of the bibliography from closed and unsaved chapters, also in a paper that has never compiled | Test, driven |
| Suggest functions and symbols with Tinymist, and put the caret between the brackets | Driven |
| Definitions, uses, outline and mistakes over several files | Test, driven |
| Bring all 300 references of the 300-page paper up to date after a new heading at its beginning | Driven, by the text of the PDF |
| Notice changes of a figure and of the bibliography in another program | Driven, with **Refresh** |
| Keep Windows line endings and a last line without an end, to the byte | Driven |
| Make a new paper, and ask which of two documents is the main one and remember it | Test, driven |
| Make the same PDF as Typst 0.15.1 | Thesis: against the official program `typst` for Windows. All 11,207 objects of the PDF have the same content, except the number that identifies the file. 24 are compressed a little differently, so the two files are not the same to the byte. Against the compiler's libraries, built here, they are |
| Show the pages as Typst draws them, with CeTZ, CeTZ-Plot and Diagraph figures | Thesis: all 99 pages against Typst's own pictures; only thin lines in small drawings are slightly heavier |
| Lead from 40 double-clicks in 28 files to the letter, or for text that a function makes to the place that uses it | Thesis, driven |
| Export the sources so that they make the same PDF again in an empty folder, to the byte | Thesis, driven, with the dialog of Windows |
| Count a font that is missing once, and name it | Test, driven |
| Export the pages after a change that is not saved, with the new text on them; export the sources | Test, driven, with the dialog of Windows |
| What the dialog for saving does when it is cancelled, when the paper changes, breaks or is repaired meanwhile, and when another project is opened: the table in [functionality](functionality.md#the-dialog-for-saving) | Driven, with the dialog of Windows; test for another project |
| Say that an archive may lack files if the paper does not compile, and add what it did not get to | Test with a mistake before a later chapter; driven |
| Name the files of a package that is only on this computer | Test of the compiler's answer |
| Look at, compare and restore earlier versions, with the live pages untouched | Test, driven; thesis: restored to the byte |
| Keep in a version what only a build knows: pictures whose names a function puts together, and texts of any kind that are printed | Test, driven |
| Say so and go on editing without the compiler, without Tinymist, or with a package that is missing | Driven |
| Start neither the compiler nor Tinymist for LaTeX, a PDF alone or Lean alone; end them with the project and the window | Driven, by the list of programs |

### Finding mathematics

Checked with a generated paper of 300 pages in 30 chapters, made for this, in which each case is planted at a known place; with a paper of awkward cases (two files of one name, labels given twice, Windows line endings, characters outside the basic plane); and with the generated one of 100 pages above. "By hand" means with the real mouse, moved by a script. "Simulated" means a TexLab that was made to answer 1.5 s late.

| Capability | Checked by |
|---|---|
| Show where a link leads without moving the page: a theorem, an equation, a reference, a whole page | Test, driven, by hand, ordinary build |
| Follow it and return, to the pixel | By hand, ordinary build |
| The same from the keyboard, in a spread, in full screen, at 175%, in a second PDF beside the manuscript, and in an earlier version of the history | Driven |
| Look at links of a PDF that was opened alone, with no TexLab, LaTeX, Lean or Lemma started | Driven, by the list of programs |
| List the five references to a theorem from a link, from the theorem or from its label, with all chapters closed and the source hidden | Test, driven, ordinary build |
| Leave out a number that was typed by hand | Driven |
| Find the same statement and references after a new theorem changed its number, and show old numbers at no time | Test, driven |
| Ask when several labels may be meant; say so when there is none | Test, driven |
| Find a formula typed with other braces, spaces and delimiters, and no other formula: another exponent, limit, letter or order | Test, driven, ordinary build |
| Keep those inside a larger formula apart | Test, driven |
| Read cells, rows, text, comments, verbatim and unfinished formulas for what they are | Test |
| Go to the right place after edits, and to none if it changed | Test, driven |
| Drop late answers after a click, typing, Escape, another tab, another search or another project | Driven (simulated) |
| Wait with Enter until the results are those of what was typed | Driven |
| Keep the unsent message and the hidden source, and compile nothing | Driven, by the record of what was started |
| Go on without TexLab, with formulas and links | Driven |

### Papers you refer to

Checked with a thesis of three files that cites a paper with proofs and displayed formulas, three versions of that paper, a page in two columns, a page without text, a PDF of 600 pages and a bibliography of 5,000 entries, all made for this unless a row says otherwise. The first five rows were also done once in the ordinary build from an empty data folder. "Live" means the public registers, asked on 28 December 2026.

| Capability | Checked by |
|---|---|
| Lead from a citation to the PDF that was chosen for it, from the source and from the pages, also with the source hidden | Test, driven, ordinary build |
| Highlight a proof with a formula in it and write a note | Test, driven, ordinary build |
| The same in a published paper with old TeX fonts (Perelman, arXiv math/0211159), over six displayed formulas and two pages, also after its bytes changed | Driven |
| Return to the file, caret and passage in one step, and go forward again | Test, driven, ordinary build |
| Find it all again after a restart | Test, driven, ordinary build |
| Leave the PDF as it is, to the byte, with nothing beside it | Test, driven, ordinary build, by the hash of the file |
| Select in one column of two, over several pages, and across a link without following it | Test, driven |
| Bookmark a page and write on it, also without text | Test, driven |
| Reach, change and remove marks with keys and with the mouse, and undo a removal | Test, driven |
| Keep the text of a note when it cannot be saved, when another window changed or removed it, and when the PDF changes under it | Test |
| After the PDF was replaced: draw nothing in a wrong place, find the words on another page, tell two equal places apart, say when a letter changed or the words are gone, and attach only when asked | Test, driven |
| Attach to nothing if the PDF changes between two actions | Test |
| Recognise a PDF that was moved, a copy, and a project that was renamed | Test; the renamed project also driven |
| Ask again if a key stands for another work than before | Test |
| Find papers to cite by author, title, year and key, also in text that is not saved and in chapters that are closed | Test, driven |
| Add only the missing key, wherever in a citation the caret is, and leave everything else to the byte | Test of every place in a text of awkward citations, driven |
| Cite in Typst a key that is also a label | Test, driven |
| Get an entry from arXiv, Crossref or DataCite, for a certain version or all of them | Test with recorded answers, live, driven |
| Refuse an answer about another number, a wrong or huge one, an unknown number, a busy register, no network | Test with recorded answers; unknown numbers also live |
| Send nothing before you ask, and nothing with looking up switched off | Test, driven |
| Three seconds between two questions to arXiv, also with two windows | Test with a clock that is set |
| Name the same paper, another version of it, or one of the same title before anything is added | Test, driven |
| Add the entry and cite it, with one undo for each; keep comments, `@string`, line endings and everything else to the byte | Test, driven |
| Make the first bibliography of a paper, in BibTeX, biblatex and Typst, so that it compiles | Test, driven |
| Resolve the new citation with BibTeX, Biber and Typst | Driven |
| Drop an answer that comes after Escape or in another project | Test |
| Keep notes, links and these PDFs out of exports, also after a build that failed | Driven, by the files in the archive |

### The window

"By hand" means with the real mouse, keyboard or clipboard, moved by a script. Every other check used the driver of the automated build.

| Capability | Checked by |
|---|---|
| Hide and show files, Lemma, typeset paper and InfoView in any order, with something always left | Test for every order of four steps, driven |
| Pull a tab to another place in the row, where it is again when the project is opened next time | Test |
| Put documents beside each other by pulling a tab to a side or by its menu, and into one row again with **Reset Layout** | Test |
| Open a project again with the same texts and PDFs beside each other, each with the room it had, the caret and the page, and the paper in front that was read last | Test |
| Leave out files that are gone without a word and without waiting, start no Lean, and keep a text in the record that another window has | Test, also with a drive letter that is not there. A network drive that takes long to answer was not tried |
| Use the same data folder with the version before: it finds its main document, texts, carets and folders, and what it does not know is still there afterwards | Test, with the way in which that version reads and writes |
| Bring back every text and PDF, in one row, if what is kept about their places is damaged | Test |
| Move a PDF with a half-written note to another place: same note, same caret, same undo | Test |
| Go to the next tab and to the document beside with the keys | Test |
| Type only into the document that was clicked, and go on after a gap between two was dragged: in the text, the search or to Lemma | Test |
| Keep InfoView while the paper beside the Lean file is read, and the find bar above its text | Test |
| Open a chapter from the page without covering the PDF that is read | Test |
| Draw two PDFs at a time, and a third one when it is asked for | Test. Measured with two PDFs of 90 pages beside each other: see Speed |
| Show where a place is on the pages, with the buttons below it free, while the window is made lower and higher | Test, driven |
| Give the pinned goals, the goals at the caret and the last message a place in InfoView, down to the smallest window, and leave the line below it free | Test, driven |
| Read a word that is wider than its pane to its end, in LaTeX, Typst and Lean, and write behind it. The file gets no line break from that | Test, driven |
| Read the tip of a button at the edge of the window, and press the button | Test at two scales |
| Find the program for Typst that was missing, at the next save or when it is asked to typeset, without opening the paper again | Test, driven |
| Read a PDF, and search a text, in the narrowest group of 240 points | Test that every button is inside of it |
| Read there what is said of a file that changed or is gone, or of a PDF that cannot be read, and close a tab with a long name | Test that the sentence and the buttons are inside of it |
| Close a tab, delete its file or have it read anew, and go on typing where you were: in the text, the search, a note or to Lemma | Test |
| Go into the paper beside the text and back as often as you like, and still go back and forward to where you were before | Test |
| Leave a tab where it was with Escape, and go on typing where you were: in the text, the search, a note or to Lemma | Test |
| Keep the place that a tab was pulled to when its file is renamed or moved, also that of a PDF or a Lean file, and the page of the PDF | Test |
| Keep a PDF open whose note cannot be saved, and go on with the note | Test |
| Close a tab with the middle button, but never that of the main document | Test |
| Give Lemma the work area and come back: same draft, same undo history, same passage, to the pixel | Driven |
| Change the arrangement without starting LaTeX, Lean or Lemma | Driven, by the record of what was started |
| Remember the arrangement of each paper, also with two papers of one name and two in one window | Test, driven |
| Remember theme, text size, place, size and maximized state of the window | Test, driven |
| Open on a monitor that can show the window when the remembered place is gone, and at a normal size after closing it minimized | Test, driven |
| Start with what can be read of damaged preferences, and keep what a newer version wrote | Test, driven |
| Keep a damaged file of preferences, projects or places under another name, and say so once | Test |
| Shrink to 980 by 620 and return to the widths chosen before | Test, driven |
| Change theme and text size with caret, selection and undo history kept | Test, driven |
| Type at once after closing Settings or the menu | Test, driven; the menu also by hand |
| Never undo in a document that is hidden | Test |
| Go through the parts of the window with F6, and through the files with the arrow keys | Test, driven |
| Move the window by its title bar, maximize with a double-click, resize at every edge, and snap to the side of the screen | By hand |
| Copy text from a PDF into another program | By hand |
| Show a failed build, a failed save and a working Lemma while their pane is hidden | Driven |
| Show what LaTeX reports in full, also in a narrow window | Driven |
| Light and dark with a PDF alone, with a paper, and with Lean and InfoView | Driven, compared by eye |

### Reading

Checked with a 90-page atlas of figures with links and bookmarks, a two-column paper with mathematics made by `pdflatex`, the pages of a manuscript that was being edited, and small PDFs without bookmarks, without text, and damaged. "To the pixel" means that pictures of the window before and after had no differing pixel, on a monitor at 100% scaling.

| Capability | Checked by |
|---|---|
| Follow a link to a theorem, look around, and return to the same place at the same height, to the pixel, again and again | Test, driven |
| Follow named places, citations, and links on the right page of a spread | Test, driven |
| Links to websites, files, programs and scripts do nothing | Test |
| Start a new way forward after going back and following another link | Test, driven |
| Find in the whole document, forward and backward, going round at the end; one step back returns to where the search began | Test, driven |
| Find ligatures, accents, divided words and formulas | Test |
| Tell "no matches" from "no text to search" | Test, driven |
| Go to a bookmark or a typed page and back | Test, driven |
| Zoom at the pointer: a dot under it moved by less than one pixel in height from 100% to 261% and back | Test, driven |
| Continuous, single pages, and both kinds of spread, keeping the page | Test, driven |
| Full screen and back, also from a maximized window, with the other panes as they were, to the pixel | Test, driven |
| Read two PDFs beside a manuscript, none moving another, to the pixel | Test, driven |
| Open a PDF again where it was left | Test, driven |
| Leave PDFs as they are: same content before and after all checks, nothing written beside them | Test, driven |
| Keep the place in the manuscript through edits, a failed build and its repair, also when the paper grows by a page | Test, driven |
| Drop pages, searches and selections that belong to an older version | Test |
| Select over links and page breaks without following anything | Test, driven |
| Open damaged, circular and absurdly large PDFs without hanging or closing the window | Test; damaged also driven |
| Read a PDF with neither LaTeX, Lean nor Lemma running | Driven |

### Lean

Checked with Lean 4.35.0 and a Mathlib of the same version, in a small project with two files. "Server test" means `cargo test` runs that project's real language server without a window. It needs `EXPOSITION_LEAN_PROJECT`.

| Capability | Checked by |
|---|---|
| Open a paper and browse its folder with no Lean running; start Lean with the first Lean file | Driven |
| Show hypotheses and all open goals, the expected type, no goal, no goals remaining, checking, and Lean unavailable, each as what it is | Server test, driven |
| Drop answers about an older text, another place or an ended session | Test, server test |
| Mark an error at its place while typing, and clear it once it is fixed | Server test, driven |
| Keep the warning of `sorry` in the text, in InfoView and in the status bar | Driven |
| Right positions with CRLF, with 𝔽 on the line and in the file name, and with Windows paths | Test, server test |
| Type symbols by abbreviation, and undo that | Test, driven |
| Suggest names, take one with Enter or Tab, close the list with Escape | Server test, driven |
| Show the type of a name under the pointer | Server test, driven |
| Open a definition in Mathlib for reading, and return | Server test, driven |
| Save, close and reopen a Lean file with the same text | Driven |
| Leave the pages where they are while working in Lean, to the pixel | Driven |
| Work without a paper, with InfoView on the right | Driven |
| Two projects open at once, each with its own server: the goals of one are never shown for the other | Test, driven once |
| End the language server or one of its files while typing: the text is saved, LaTeX goes on, and a retry continues with the current text | Driven |
| Refuse a Lean file that is open in another window at once, and open it when it is free | Driven |
| Missing Lean version, packages missing or not at a readable revision, or no project: say so, start and fetch nothing | Test, driven |
| End Lean with the window and with **Quit eXposition**, and leave another Lean alone | Driven |
| Look into any part of a goal by pointer or by keyboard, a part of a part, and back | Test, server test, driven |
| Pin a goal: it follows edits, and goes when its place is deleted | Test, driven |
| Drop a card, a pin's answer or a press that belongs to an older text, a closed file or an ended server | Test |
| Hand back to Lean everything it holds for a goal, also when an answer comes after it was given up | Test, driven by the record of what is held |
| Take a suggestion of Lean as one edit and one undo; refuse one for another text, another file or several files | Test, server test, driven |
| Leave the keyboard where it is when a suggestion comes late | Driven |
| List what is unfinished in a file of 1,300 lines while Lean checks, after an edit near its end, without words in comments | Test, driven |
| Outline, declarations of the project and its packages, uses by file, and the way back | Test, server test, driven |
| Lean 4.27.0, which writes its references in the older way: suggestions, goals and what is unfinished | Driven in one small file |

**From a statement to its proof.** Checked with the same small paper in LaTeX and in Typst, two chapters, and a Lean file with two theorems named `pair`. "Ordinary" is the plain build, with keys and clicks sent to it by a script.

| Capability | Checked by |
|---|---|
| Link a labelled statement from the page or the source, with a choice between declarations of the same short name | Test, ordinary |
| Go to the proof and back, also after following a definition into another file | Ordinary |
| Move the theorem to the next chapter, where 4.7 becomes 5.2: the link goes along, and the new 4.7 has none | Test, ordinary |
| Ask, and lead nowhere, when the label is given twice, or stands at another statement | Test, ordinary |
| Ask when the declaration says something else, is renamed, missing or there twice; tell a changed proof from a changed statement | Test |
| Follow an edit that is not saved, its undo, and a version brought back from the history | Test, driven |
| Keep links after a restart, and when a paper, a Lean file or the project is renamed or moved | Test; restart ordinary |
| Keep the links of two projects apart, also with the same labels | Test |
| Read a paper with links without starting Lean | Ordinary, by the list of programs |

### The conversation

| Capability | Checked by |
|---|---|
| Dots, then the answer in the same place, with one hop | Driven, recorded frame by frame |
| No hop for an answer that was stopped or was there before | Driven. For one that failed, by reading the code |
| The poses of the mark follow the design's table | Test |
| Ask for no frames while nothing visible moves: at rest, scrolled away, hidden or minimized. Go on when it is seen again | Test for the mark, driven, by counting frames and waits |
| Older messages leave no waits behind and cost nothing at rest | Counted with 219 prepared exchanges |
| Keep the reader's place when the window, the pane or the text size changes, and when an answer arrives while they read elsewhere | By hand, driven |
| Keep the unsent message, the page and the source through all of it | Driven |
| Progress, Stop, Pause, Go on, changes, undo and redo inside the bubbles | Driven |
| Show headings, lists, tables, code and mathematics, and what is not understood as it was written | Test, driven |
| Copy an answer with its mathematics in TeX | Test |
| Stand still when Windows shows no animations, asked at the start and when the window gets the focus | Driven, both ways, with a stand-in for the answer of Windows. The answer itself was only read while animations were on |

Only in the demonstration, which is not part of a build without debug assertions, such as a release build (checked in the program file): the displayed equation, the code and the figure of the roots of unity. The slider was dragged by hand and moved with keys, the figure was played, paused, enlarged and closed again.

### Lemma and the paper

| Capability | Checked by |
|---|---|
| Ask **Is this correct?** about a theorem in a chapter, in LaTeX and Typst, from the source and from the page: Lemma gets the theorem as it reads now, and is told where its definitions and the notation are | Test, driven |
| A definition in another tab counts as it is on the screen, saved or not | Test, driven |
| Follow the passage through edits and into the next questions, and say so when it cannot be followed | Test, driven |
| A question that only asks changes nothing, whatever is allowed | Test, driven |
| Change something only in a project that is trusted, after a yes if that is wanted, and not at all if the passage was changed meanwhile | Test, driven |
| Make each change once, also when the window or Lemma ends in the middle of it | Test, process test, driven |
| Undo and redo what Lemma changed, and keep what was typed since | Test, driven |
| Move a theorem to another chapter with its label. Its link to Lean stays with it, and the theorem that now has its number gets none | Test, driven, in LaTeX and Typst |
| Make, move and delete files, with the Recycle Bin and a question before each deletion, and take all of it back | Test, driven |
| Put a passage that Lemma took out back in its place, also after the window was closed and another program wrote above it | Test, driven |
| Put a figure that a program made into the paper, and build it | Driven, in LaTeX and Typst |
| Keep two windows with files of the same names apart | Process test, driven |
| Ask without a project: nothing of it is sent, not even names | Test, driven |
| Search in public without anything of the project, and list the sources | Test, driven with stand-ins for both providers |

### PDFs and files for Lemma

Driven with papers made for this: two of the same name in different folders, one of 400 pages, a scan, a page of formulas and one that was replaced during the conversation. What the stand-in for the provider received was compared with the files.

| Capability | Checked by |
|---|---|
| Find a PDF of the project that is not open, by its words, its name or its title, and read only the pages that matter | Test, driven |
| Lead from an answer to the page it names, with the passage marked | Test, driven |
| Find a word on page 397 of 400 | Driven |
| Look at a page as a picture where the model can, such as a scan | Test, driven |
| Say that a page is a scan, or that its formulas can be misread; tell that apart from no match, a password and damage | Test, driven |
| Say that a PDF was replaced since the answer, and refuse to read the old version in its place | Test, driven |
| Send nothing of a PDF outside the project, and nothing of the files beside a PDF that was opened alone | Test, driven, by what the provider received |
| Ask about a passage selected in any PDF, with its page | Test |
| Attach files of any place with **+**, from the list of files, from File Explorer or by pasting a picture, several at a time | Test. The list and File Explorer also driven, with the mouse |
| Make an editable card of a long paste | Test |
| Let a file be read and let programs use it by two separate choices | Test, driven |
| Give a text to Lemma letter for letter, with letters from several scripts | Test, driven |
| Attach what is on the screen of an open file, saved or not | Test, driven |
| Bring back an unsent message with its files after a restart, and ask nothing by itself | Test, driven |

### Lemma's accounts, limits and work

| Capability | Checked by |
|---|---|
| Sign in with ChatGPT in the browser, cancel, sign out, and switch the way off | Package test for the switch. The rest driven, with a stand-in for OpenAI's sign-in |
| Save, replace and remove keys. A key is in no record, no log and no argument | Process test, package test, driven |
| Ask before another account pays for a conversation, and never pay with another by itself | Test, driven |
| Queue questions, add to the one that is open, pause, go on and stop | Test, driven |
| Pause at a limit, and go on with more of what was used up | Test for requests, time and cost. Requests also driven |
| With a plan, go past 24 requests with no count of them; keep to a count that you have set | Test, driven |
| Set up what a calculation needs after one yes: with its size, a way to cancel, and the calculation once it is there | Test, driven with a stand-in for PyPI |
| Ask again for nothing that is there, also without a network | Driven |
| Set up common packages without asking, only if you chose that; fetch and look up nothing with **Never download** | Driven, by the list of what was fetched |
| Refuse a package that is not the one PyPI names, and one that broke off | Driven |
| Go on with a question whose approval was still open when Lemma ended | Test, driven |
| Have two conversations beside each other answered at the same time, each with its own message, files, approval and **Stop** | Test, driven |
| Close one of them while it is answered: it is finished in the background, and the other goes on | Driven |
| Persist, programs, a helper that works alone and one that looks for errors | Driven |
| Check a coloring of a graph and a refutation, and refuse wrong ones | Package test. The coloring also driven |
| Bring a file of yours to programs, with the columns that you choose | Test, driven |
| Read the goal and Lean's messages of a file that is open in eXposition | Test, driven |
| Keep a file with the program that made it, save a copy, export it with its sources and look at it again | Package test, driven |
| List, open and delete conversations | Driven |
| Show the messages of the earlier demonstration apart, and undo its edits | Test, driven |

### The program between the window and Lemma

| Capability | Checked by |
|---|---|
| Open, write, save, typeset and navigate with no Lemma running | Driven |
| Start only the Lemma that came along and is unchanged | Test, process test, driven |
| With a changed part that only programs need, go on answering, run none, and say why | Test, driven |
| Come back while a question goes on without a window: see it at work, and take that leave back | Test, driven |
| Go back to the version before this one and forth again, with conversations and unsaved text still there | Driven |
| Give a question to one window, and read only what is saved when that is gone | Process test |
| End Lemma, or the window, during a question: nothing is sent or changed twice, and the question goes on from its conversation | Process test, package test, driven |
| Quit, and leave no program running | Process test, package test, driven |
| Keep automated tests out of your own data folder: without a folder of their own, neither the automated window nor the runtime starts | Test, process test, driven |

## Speed

**Start and memory.** Measured on 30 December 2026 with release builds on one Windows 11 machine with 16 logical processors and an RTX 5070 Ti, five starts each in turns with the sample paper. **Before** is the version that did not yet share its foundation with Xvibecode.

| | Before | Now |
|---|---|---|
| From the start to the window | 637 ms | 276 ms |
| To the paper on the screen | 736 ms | 569 ms |
| Private memory, used or reserved, after 30 seconds of rest | 440 MB | 383 MB |
| Of the working set, not shared with other programs | 262 MB | 219 MB |
| Working set | 342 MB | 273 MB |
| Handles and threads | 702 and 38 | 434 and 18 |
| Private memory after three times through a PDF of 90 pages, one run each | 813 MB, the day before | 577 MB |

Nearly all of the difference is the way to the graphics card. Before, the library that draws started every driver for Vulkan, Direct3D 12 and OpenGL and used one of them. Now eXposition first asks whether OpenGL can do what is needed, and then only that is started. Where it cannot, all is as before. Where both versions are made to use OpenGL, this one takes 11 MB more at rest and 33 MB more after the PDF, for asking the driver first. They take the same time: a letter is on the screen after 6 ms, a turn of the wheel in the 90 pages after 6 ms, the pages after a letter in 100 pages of LaTeX after 0.94 s and in 300 pages of Typst after 0.12 s.

Two PDFs of 90 pages beside each other, both read: a turn of the wheel is on the screen after 6 ms, as with one, 95% within 12 ms instead of 7. The second one takes 170 to 190 MB more, which is why no more than two draw at once.

**With Lemma as a program of its own.** Measured on 1 January 2027 with release builds on the same machine, five starts each in turns with a paper of one page. **Before** is the version whose Lemma was a demonstration. These are the middle values.

| | Before | Now |
|---|---|---|
| From the start to the window | 277 ms | 278 ms |
| To the paper on the screen | 529 ms | 520 ms |
| To the paper on the screen, the very first time | 1077 ms | 1094 ms |
| Private memory after 30 seconds of rest | 377 MB | 381 MB |
| Of the working set, not shared with other programs | 210 MB | 215 MB |
| Handles and threads | 445 and 18 | 445 and 18 |
| Processor time in a minute of rest, one run each | 0.50 s | 0.42 s |
| The window is free again after a letter, the slowest 5 of 100 | 3.7 ms or more | 2.8 ms or more |
| From a letter to the new page in LaTeX | 0.82 s | 0.82 s |
| The same in Typst | 40 ms | 43 ms |
| The programs on the disk | 112 MB | 116 MB, and 49 MB for Lemma |

Lemma does not run in any of these. It is ready 0.1 s after something needs it, with all its 613 files compared. With a stand-in for the provider and a development build, a question leaves after 29 ms and its whole answer is on the screen after 64 ms, 95% within 101. **Stop** ends an answer after 41 ms, and a program that runs for it within 0.35 s. **Pause** lets the step end that is going on. What a real provider needs comes on top.

The figures further down are from earlier versions, most of them from development builds. Their memory includes the other drivers.

Measured on 25 December 2026 with a development build, on one Windows 11 machine with 16 logical processors, before Lemma became a program of its own. Times run from the start of LaTeX until the pages are linked to their source.

| Paper | Rebuild | Of which LaTeX |
|---|---|---|
| The two-page sample | 0.22 s | most of it |
| 47 generated pages with mathematics, tables and footnotes | 0.39 s | not measured |
| 90 generated pages of plain text | 0.52 to 0.54 s (6.0 s before the text matching was rewritten) | 0.23 s |

While the 90-page paper was rebuilt, the window answered a key press within 17 ms, the same as when idle.

Typesetting, measured on 27 December with development builds of the version before and this one, in turns. The time is from saving a letter until the new pages are shown, the middle of ten edits:

| Paper | Version before | This one | Of which LaTeX | Runs of LaTeX |
|---|---|---|---|---|
| Two pages | 0.10 s | 0.10 s | 0.08 s | 1 |
| 90 pages of text | 0.45 s | 0.45 s | 0.18 s | 1 |
| 100 pages, 400 formulas, TikZ | 0.58 s | 0.58 s | 0.45 s | 1 |
| 200 citations, BibTeX | 0.13 s, without the bibliography | 0.32 s | 0.30 s with latexmk | 1 |
| 200 citations, Biber | 0.47 s, without the bibliography | 0.96 s | 0.94 s with latexmk | 1 |

A change in the bibliography itself takes 0.34 s with BibTeX and 3.0 s with Biber, and the first build of these papers 1.0 and 3.9 s. The window held as much memory as before: 0.45 GB with the 90 pages and 0.60 GB with the 100.

On 25 December the 90-page paper was timed again, seven rebuilds at a time and in turns: 0.58 and 0.59 s with the earlier version, 0.59 and 0.59 s with this one. The machine was slower than before. The change did not make a measurable difference. Opening the paper again without compiling took 0.41 s.

Reading, measured on 26 December 2026 with a development build on the same machine: while the wheel went through all 90 pages of the atlas as fast as it could, eight times in a row, the window never took longer than 30 ms to answer. The window then held about 0.8 GB, against 0.6 GB with only a small manuscript open, and did not grow after the third time.

The version history, on 27 December. The same papers, eight edits each, with this version, which keeps the history, against the figures above: 0.11, 0.47, 0.60, 0.32 and 0.98 s, with one build for each edit and the same memory. A window at rest wrote nothing to the history in 20 seconds and used no more of the processor with the history open than without.

What 500 versions take, one every five minutes, each with a sentence or an equation that is new or changed. Measured by a test in a development build, with generated text that compresses about as well as real papers. An earlier table here was measured with one sentence repeated, which compresses far better, and gave much too little.

| | One file of 327 kB | One chapter of 26 kB among forty |
|---|---|---|
| All versions, as if copied | 211 MB | 575 MB |
| Most on the disk while writing, with SQLite's temporary files | 69 MB | 25 MB |
| Most while thinning | 91 MB | 27 MB |
| After thinning | 44 MB | 17 MB |
| Before a save, middle and longest | 0.3 and 11 ms | 0.7 and 12 ms |
| After a save, middle and longest | 5 and 28 ms | 1.4 and 10 ms |

Each version keeps the changed files whole, compressed. A long paper in one file therefore needs several times more room than one in chapters.

A project of 5,000 small sources and 1,500 data files, in the same way: it was in the history 10 to 13 seconds after it was opened, and a letter typed meanwhile was answered as fast as one typed later. A version of it takes about 0.4 MB even if one file changed, so the 512 MB are full after roughly 1,200 versions. Opening the history took about half a second, and restoring 300 files a little over one. Restoring 2,000 files took 5 to 9 seconds in the test.

Panes and typing, measured on 26 December with development builds of the version before and this one, by the processor time of the window: a key in the 8-page test paper took 2 to 17 ms in both, depending on when a build ran. A step of resizing the window took 47 to 50 ms before and 42 to 65 ms now.

The conversation, on the same machine and on 26 December with a development build. The screen shows 164 frames in a second. Both columns are measured for the window's process alone: processor time as a share of one processor, and the time the graphics card (RTX 5070 Ti) worked for it, by the counters of Windows. The card runs at a low clock under so little load, so its share says little about other cards.

| | Processor | Graphics card |
|---|---|---|
| Nothing moves, 3 to 219 exchanges | 1 to 2 % | 0.2 % |
| Waiting for an answer, dots and mark in view | 5 to 8 % | 1.5 % |
| The same, scrolled out of view, in a hidden pane or minimized | 1 to 3 % | 0.2 % |
| The figure while it plays, for 4 seconds | 14 to 21 % | 4.5 % |

Every frame paints the whole window. The dots are held to about 50 frames in a second for that reason. A hop and the figure are drawn at the full rate of the screen, a hop in about 90 frames. At rest the window paints twice in a second, for the caret. Memory grew by about half a megabyte for each exchange. Typing took 3 to 5 ms for a key and a step of resizing 50 to 55 ms, no more than before.

Projects, measured on 27 December with development builds. The time from starting the program to starting LaTeX, four times each:

| | Version before | This one |
|---|---|---|
| Two small files | 103 to 105 ms | 106 to 136 ms |
| 5,001 files beside 20,000 excluded ones | 105 to 111 ms | 108 to 126 ms |

In the large project, each letter typed into the search for a file, each step in the list and a refresh were answered within 21 ms, which is about a frame of the script's own waiting. Changing to it from another project took about 40 ms, and used the pages that were there. The version before had no search and could not change projects, so there is nothing to compare these with.

A generated manuscript of 106 pages in 26 files, with 168 theorems and references between its chapters, on the same day:

| | |
|---|---|
| First build, three runs of LaTeX | 2.0 s |
| From a saved sentence in a chapter to the new pages, one run | 0.54 s |
| The same with a new section, two runs | 1.04 s |
| Opening the project again with unchanged files, no run | 0.26 to 0.31 s |
| Double-click on a page in three chapters, until the window answered | 14, 24 and 28 ms |
| Keys and changes of file while builds were running | at most 27 ms |

Writing, measured on 27 December with development builds of the version before and this one, by a script that types. The time is what one letter takes from the script to the window and back, four times 25 letters each:

| | Version before | This one |
|---|---|---|
| In a chapter of 127 lines, in a paper of 41 files | 12.3 to 13.7 ms | 11.8 to 14.3 ms |
| In a source of 20,000 lines, 1.3 MB | 17.5 to 18.2 ms | 18.1 to 20.0 ms |
| Builds and runs of LaTeX for the same work | 2 and 3 | 2 and 3 |
| Processor time in 5 s at rest | 0.28 s | 0.00 to 0.20 s in three runs |

An earlier run of this version took 25.6 ms for a letter in the long source once. Looked into later: most of these times is the script and its wait for the next frame. A key that does nothing takes it 14.5 ms in the chapter and 16 to 17.5 ms in the long source. Measured inside the window, a letter in the long source costs about 8 ms, at most 12: about 3 for counting wrapped lines, as before this version, 2 for the edit with what TexLab is told, 1 for colours. In a chapter it is well under 1 ms. Some of this work grows with the length of the file. It fits in a frame, and was left as it is.

With a generated bibliography of 5,000 entries, suggestions for `\cite{` came within 0.2 s, and F12 found an entry in as much. A label used 4,000 times was listed with all its places in 0.4 s. A text file of 60 MB in the folder is passed over by the search, which says so.

In the same large paper, once or twice each: the first suggestions were there 0.2 s after the last of 17 letters, for which the script took 1.6 s while TexLab started and read the paper. Later ones, the outline of 1,040 entries and a search through 2,000 notes took about 0.2 s, and the last line of the long source 0.4 s. About 0.2 s of each is the script's own look at the window, so these say only that nothing took much longer. TexLab held 36 to 100 MB. Ending it took 2 to 11 ms.

Finding mathematics, measured on 27 December with a development build that noted the times itself:

| | 300 pages, 30 chapters | 100 pages, 10 chapters |
|---|---|---|
| Preview of a link, after the pointer rested on it for 0.3 s | 2 to 4 ms | 2 to 3 ms |
| References to a statement, listed | 4 to 5 ms; the first time 0.12 s | 3 ms |
| A formula, from the last key to the list | 0.19 s | 0.15 s |
| Of that, waiting whether more is typed | 0.12 s | 0.12 s |
| The same until page numbers and the picture are there | 0.20 s | 0.17 to 0.21 s |
| From one result to the next, with its picture | 2 to 4 ms | not measured |

TexLab was running already. If the question has to start it, the list is there after about 0.4 s. Scrolling, builds and rest were compared with the version before, in turns, in the 300-page paper: from an edit to its pages 1.09 to 1.11 s before and 1.08 to 1.10 s now, with one build for each edit in both; 95% of answers during fast scrolling within 1.4 ms in both; at rest 1.2% of one processor before and 1.6% now, in the mean of eight samples that lay between 0.4 and 3.2%. The window held 0.53 and 0.58 GB before, and 0.59 GB twice now.

Looked into on 28 December with an ordinary development build that counted what it holds: of the 0.60 GB of the process in the 300-page paper, 65 MB were its own data. The rest belongs mostly to drawing and to memory kept for reuse. After 25, 50, 75 and 100 formula searches its own data were 67, 68, 67 and 67 MB, and the process 0.60, 0.60, 0.66 and 0.60 GB. Pages that were scrolled through are kept up to 160 MB. Changing between two projects six times left one of them in memory, and closing it left 18 MB of own data, while the process still held 0.48 GB.

Typing in the same paper on 28 December, by a script that sends keys and asks the ordinary window about every millisecond whether it answers. The time is the longest silence after a key:

| | Middle | 95% within | Longest |
|---|---|---|---|
| In a chapter, no search | 1.0 ms | 3.0 ms | 32 ms |
| In a chapter while its pages are typeset again | 1.8 ms | 15 ms | 30 ms |
| In a chapter with the list of labels open | 26 ms | 28 ms | 37 ms |
| A formula in the search field, a search after every key | 0.4 ms | 1.4 ms | 6 ms |
| The first search right after an edit | 1.2 ms | 29 ms | 29 ms |
| In the list of statements, 614 entries | 0.6 ms | 2.8 ms | 31 ms |

Typst, measured on 28 December with an ordinary development build, in which the compiler itself is optimised. The papers are generated, with two formulas and two references on each page. The times are from the key to the pages on the screen, for 30 single letters in the first chapter:

| | 10 pages | 200 pages | 300 pages |
|---|---|---|---|
| From starting the program to the first pages | 0.73 s | 0.73 s | 0.76 s |
| A letter, middle | 15 ms | 91 ms | 123 ms |
| A letter, 95% within | 20 ms | 97 ms | 130 ms |
| Of that, showing the pages | 1 ms | 3 ms | 4 ms |
| 102 letters, one every 40 ms: texts typeset | 103 | 63 | 42 |
| The same: how often new pages were shown | 103 | 12 | 12 |
| Longest time that the window did not answer meanwhile | at most 28 ms in all three | | |
| Memory of the window, before and after 100 edits | 575 and 640 MB | 538 and 596 MB | 536 and 542 MB |
| Memory of the compiler, before and after | 39 and 39 MB | 181 and 216 MB | 284 and 290 MB |

Four later runs with the 300 pages gave 130 to 161 ms for the middle letter. In two of them other programs were busy on the machine; then single letters took up to 0.45 s, and the window did not answer for 0.15 s three times.

The thesis of 99 pages, 40 single letters in a long chapter: 0.25 s to typeset, 0.30 s to the pages on the screen, 95% within 0.33 s. Typst's own libraries need 0.22 s for the same edits. The first pages took 1.4 to 1.9 s. Over 300 edits the compiler stayed at about 920 MB and the window between 650 and 740 MB.

After 700 edits of the 10 pages the window held about 580 MB. At rest the compiler used no processor time in ten seconds, and the window as much as before. The first paper after the computer was started takes most of a second longer, while the fonts are read. Tinymist held 25 MB, since it is not asked to typeset anything. Changing the desktop and building it again takes 4.4 s, against 4.6 s before Typst was there.

Lean, on the same machine as above and on 25 December, with the project described above:

| | Time |
|---|---|
| First goals after opening the first file | 7 to 9 s; 28 to 34 s when Mathlib had not been read since the computer started |
| First goals in a second file | about 5 s |
| Goals after moving the caret, once the file is checked | 1 to 30 ms for Lean's answer |
| An error in a short proof, from typing to the mark | about 0.15 s |
| Twenty keys in a file of 3,000 lines | 0.50 s, against 0.47 s in one of 14 lines; most of it is the script that types |

Memory of Lean in the same project, whose files import parts of Mathlib:

| | In memory | Of that, not shared | Reserved |
|---|---|---|---|
| Each file | 0.94 GB | 0.11 GB | 2.2 GB |
| The server and Lake together | 1.6 GB | 1.2 GB | 2.1 GB |

- Files share most of what they hold, the compiled Mathlib. One more file took about 0.14 GB of free memory.
- "Reserved" is what Windows counts against its limit, the size of memory and page file together. Here the machine's total rose by 2.1 to 2.6 GB with each file. With a small page file, this limit comes first.

The window held about 0.4 GB.

Looking into goals, on 28 and 29 December with the same project and Lean 4.35.0. "Before" is the version without it, on the same day and machine. Mathlib had been read since the computer started.

| | Before | Now |
|---|---|---|
| First goals after opening the first file, five starts each | 7.1 to 8.2 s | 7.1 to 7.3 s |
| Lean's answer after moving the caret, 73 places | 2 ms, 95% within 3 ms | 2 to 3 ms, 95% within 4 ms |
| Lean's answer about a part of a goal, 70 parts | | 3 ms, 95% within 5 ms |
| The window with one file | 367 to 369 MB | 373 to 381 MB |

These are the times until Lean's answer is in the window, not until it is drawn. After 60 cards the window held 12 MB more, after pinning 40 times 5 MB. The first goals took 45 to 51 s when Mathlib had to be read from the disk again. A search through Mathlib's names takes under a second. A file that imports all of Mathlib took three minutes to its first goal on this machine, measured with the version before.

- These papers are generated and use few packages. No real long paper has been measured.
- The first build after opening takes longer: 0.69 s for the 90 pages.
- LaTeX runs up to four times when references change, and each run adds its full time. With a bibliography, latexmk decides how often.
- Pages are processed on half of the logical processors, so a smaller machine takes longer.

Papers you refer to, measured on 28 December 2026 with a development build. The script's own look at the window, about 0.17 s, is in the times for marks.

| | |
|---|---|
| The list of 5,000 entries, for the first time and again | 0.21 and 0.01 s |
| A letter typed in that list | 4 to 21 ms |
| From the list of marks to a mark in a PDF of 600 pages | 0.32 to 0.34 s |
| Memory with that PDF: at first, at most, and after it was replaced 24 times | 491, 648 and 503 MB |
| Processor time in 30 s at rest | 0.27 s |
| Building again after a change in the window, version before and this one | 4.9 and 5.3 s |

## Limitations

**Lemma**
- It was never tried with OpenAI or Anthropic themselves: no real question, sign-in, renewal, bill or refusal. What their models say about a paper, and how well, is not known from here.
- What a model says can be wrong, also when it sounds certain. A helper is the same model. Only what a checker or Lean accepted was checked, and only as it is stated there.
- Your question and what Lemma reads for it leave your computer. Conversations on this computer are not encrypted.
- Which words of a question ask for a change is told from its first words, in English. In doubt it only reads, or asks. The button beside the project decides instead.
- What a passage depends on is found by reading the text: labels, citations, commands and definitions. What a package or a macro makes up is not found. Lemma can still read the files.
- It writes texts of the project: LaTeX, Typst, bibliographies, Lean and plain text. It reads these, PDFs, pictures and tables of values. It reads no notebook.
- The text of a PDF is taken as the file has it. Formulas come as one line and can be misread, and a scan has no text at all. Both can be looked at as a picture only if the model can do that. Nothing is recognized on this computer.
- A PDF that a bibliography names outside the project is read only once you have allowed it for that conversation.
- A folder cannot be attached, only the files in it.
- It reads goals only from a Lean file that is open while its server runs. It starts none.
- Three conversations can work at a time with each provider. Questions in a fourth wait.
- Two conversations that stand beside each other in a small window have little room. Below about 180 points a button of a card can reach over its edge.
- A conversation keeps its provider and model.
- The dollars are list prices and an upper estimate, not your bill. A ChatGPT plan has a limit of its own that is not shown.
- Without a window, files are read as they are saved and nothing is changed.
- Programs in C++ and proofs in Lean with Mathlib need a download that is always asked about. Only packages with a wheel for Windows can be used. From eXposition, these downloads were tried with a stand-in for PyPI only.
- Where Windows cannot cut a program off from your files and the network, none is run. Asking and reading go on.
- Which Lemma is used is fixed for each version of eXposition. Another one is refused, also a newer one.
- Its icon may be hidden behind the **^** arrow of the taskbar. Windows decides that.
- The connection between the programs is open to your Windows account only. Another program that runs under your account could use it to ask questions that your account pays for, to read conversations, or to quit.

**Lean**
- Nothing is installed, fetched or built. A file that imports another file of the project sees that one as it was last built with `lake build`, not as it is in the editor.
- About 460 abbreviations are known, fewer than the extension for VS Code has. 24 of them give something else than there: `\int` is ∫ here and ℤ there. [All of them](../crates/exposition-workspace/src/lean/ABBREVIATIONS.md)
- Widgets, which are small programs that a package shows in its goals, are not run. What they stand for is shown as text.
- One goal can be pinned. Two states are not compared.
- No renaming, no folding and no formatting. A suggestion that would change another file is refused.
- Looking for uses and in packages sees files as they were last built. In files that were never built it finds nothing.
- Lean's own colouring is used for keywords only.
- A long suggestion that Lean writes over several lines is put in as Lean wrote it. Inside of brackets on one line it can be wrong, which Lean then says. Undo takes it back.
- What is unfinished is found by its words, `sorry` and `admit`. That a proof leans on another one that is unfinished, or on an axiom, is not listed. `#print axioms` tells.

**Links to Lean**
- That two statements correspond is what you said. Nothing checks it, and Lean does not know of the paper.
- Only what has a label can be linked, to one declaration. The declaration has to be written in a file of the project, not made by a macro or in a package.
- What a declaration says is compared by its words, with the variables and open namespaces before it. A definition it uses can change without the link noticing. In a `def` or a `structure` every change counts. Where the proof begins cannot always be told, and then every change asks.
- If a chapter is read by a name that a macro or a loop makes, no link of that paper is certain, and none can be made.
- Links are kept on this computer and do not travel with the project.
- The memory of Lean is not limited, and every file open in a tab adds to it.

**Papers**
- References in LaTeX are never rewritten. After a file is renamed or moved, `\input` and the like are yours to change.
- The main document cannot be renamed, moved or deleted from the list while the paper is built from it. Close the project and use File Explorer.
- A file that LaTeX only asks about, as with `\InputIfFileExists`, and that is made later, is not noticed until the next build. F5 helps.
- Files over 4 MB, such as figures, count as unchanged when their size and time are.
- What another program changes is noticed when you come back to the window, not while you are away.
- Text that was never saved is offered when its file is opened. If the file was deleted, was renamed while it was closed, or has a name now that is not that of a text, nothing offers it. It stays in the folder `unsaved` of the data folder.
- With a bibliography or an index, each build goes through latexmk, which adds about 0.2 s.
- Settings for latexmk and Biber in the folder of a paper are not read, since they can run programs. Papers that need them, or shell escape, as `minted` does, do not compile here.
- latexmk refuses a main document with `$`, `%` or `~` in its name. Such a paper is compiled without its bibliography.
- BibTeX finds no citations in a chapter that is included with `\include` from a path with spaces. `\input` works.
- TeX Live does not run pdfLaTeX and XeLaTeX from a folder with letters that are not ASCII. The window says so. The folder of your paper may have such letters.
- Glossaries, and tools that a package asks to be run beside BibTeX, Biber and MakeIndex, are not run.
- Files must be UTF-8.
- A run of LaTeX is stopped after two minutes, and one of latexmk after ten.
- A passage is not linked to its source when its length on the page times its length in the source, in characters, exceeds 40 million. This has not been seen in practice.
- Text produced by macros, and some symbols, may have no exact source. Double-clicking there may do nothing.
- eXposition has no dialog for printing of its own. If your PDF program has no command for it, as browsers do not, the pages open there.
- The archive of the sources holds what the last run read. A file that is only used under a condition that was not met is not in it.

**Typst**
- The version is the one built in, 0.15.1. A paper that needs another may not compile, or may look different.
- Packages are not fetched, and fonts are not installed. A template from Typst's collection has to be there already.
- In a long paper the pages lag behind fast typing by one or two letters, at most about 0.4 s. While a text cannot be typeset, the sign above the pages turns grey at once, but its word stays **Built** for a moment. An export looks at the text itself and is not fooled by either.
- The list of statements and the suggestions have no numbers. A figure is previewed there with its caption, not always with the picture. There is no list of proofs.
- Results are recognised by their label and by the names of common functions, such as `theorem`. What a function of yours writes, and labels that it makes, are not known.
- Formulas cannot be searched for by what they are. In both languages **Ctrl+Shift+F** finds their text.
- Bibliographies in the format of Typst's own (`.yml`) are read and can be cited from, but nothing is added to them here.
- References are listed within the paper. If a file is not part of it, then within that file and what it includes.
- If a file is only read under a condition that was not met, it is not in the exported sources. The archive of a paper that does not compile may lack more, and says so in a note.
- If something goes wrong inside a package while the pages are laid out, for example in a CeTZ drawing, Typst does not say which place of the paper used it. The message has no line then.
- A paper that is long and uses many packages takes much memory: the compiler about 0.9 GB for the thesis named above.
- Settings such as inputs for `sys.inputs`, another root folder or HTML as the result are not offered.

**Version history**
- It is on this computer only and is no backup.
- What was typed and not yet saved is in no version. Autosave writes about every two seconds at the latest while you type. Text that cannot be saved is kept, but only the latest, until it is saved or discarded.
- What another program did is known only when eXposition looks: several of its changes may be one version, and what it changed and changed back is not seen.
- Of figures over 8 MB, sources over 16 MB, and figures and data beyond 128 MB in one version, only the names are kept. Of a project, 20,000 files are looked at.
- Pages of a version are typeset by the LaTeX of today and can differ from those of that day, unless they were preserved. This needs a data folder whose path has only ASCII letters, with pdfLaTeX and XeLaTeX of TeX Live.
- After a project was moved or renamed outside eXposition, its history begins anew. The one before belongs to the old path and comes back with it.
- It cannot be seen in the window how much room the history takes, and single versions cannot be deleted.
- The first look at a project takes longer the more files it has, and more than in proportion: about ten seconds for 6,500 files. With the 20,000 it may look at, this was not measured.
- While a file cannot be read after a restore was cut short, the question comes back each time the project is opened. It can be ended only when every file can be read.
- A file that is deleted and later comes back with other capitals in its name counts as another file. Its earlier versions cannot be restored in its place, only into a new folder.
- Versions of two projects cannot be compared, nor two earlier versions with each other. There are no branches, and nothing is merged.
- Restoring brings back text and figures, not the conversation with Lemma.

**Reading**
- Highlights, notes and bookmarks are seen in eXposition only. They are not written into the PDF, cannot be exported, and are not taken from marks that a PDF brings along. Forms cannot be filled in.
- A scanned page has no text to search or select. There is no text recognition.
- PDFs with a password cannot be opened.
- Links to other documents and to websites do nothing, on purpose.
- A PDF that was opened without a project is not opened again by itself, but it remembers its place.
- A PDF is held in memory as a whole while it is open.
- Animation, sound, video and scripts in a PDF are ignored.

**Papers you refer to**
- A PDF has to be on your computer. None is looked for or downloaded.
- While a PDF is open, a change to it is noticed when the window is used again, or with **Refresh**.
- A bibliography that only LaTeX finds, in its own folders, is not found here. The window says that it is missing. One whose name comes from a macro, or that is on the internet, is not read.
- Entries written with `\bibitem` cannot be linked or cited from the list. The window says so.
- Making a new bibliography is not undone by Ctrl+Z. What was written into the paper for it is.
- While you type in a LaTeX citation, suggestions need TexLab. The list with Ctrl+Shift+C does not.
- A highlight covers whole letters, so the bar of a fraction or a root between them may stay without colour. One that goes over a page break covers the page number too.
- For the internet, the proxy that is set in Windows is used, but not one that comes from a configuration script.
- Notes are plain text. A note cannot be seen from the citation, only in the PDF.

**Finding mathematics**
- An item of a list is shown as "Item" with its label, since TexLab may give it a wrong number. A section with a formula in its title is listed without its number, and formulas in titles are shown as LaTeX.
- Formulas are looked for in LaTeX files only, and compared as they are written. No macro is replaced by what it stands for, and nothing is known about what is equal.
- Formulas are looked for between `$`, `\(`, `\[` and in the displays of LaTeX and amsmath. Those in `\ensuremath`, in displays that you defined yourself, or between `\iffalse` and `\fi` are not found. Other conditions are not evaluated: both sides are searched.
- A formula that does not end is left out, up to the next paragraph that can be read.
- In a paper that is opened as a PDF alone, only previews work. References and formulas need the source.
- Statements and references need TexLab, and a label. Uses of an entry made with `\bibitem` are not listed. A use through a command of your own, such as `\newcommand{\thmref}[1]{Theorem~\ref{#1}}`, is not listed, and neither is `\hyperref[label]{words}`. TexLab does not count them.
- PDFs without links have no previews. A number in their text is not guessed to be a link.
- What is lit up on a page follows its text, so an integral sign or a root may stay without colour.
- 500 places are shown at most.

**Editor**
- No spelling check, folding, formatting or snippets of your own.
- Lean files have no find and replace of their own. Finding in the project includes them.
- Replacing, and changing the name of a label, is for one file at a time.
- **TexLab** is not part of eXposition and is not installed by it. Version 5.26.0 stops as soon as the path of a file in the project contains `[`, `]` or `^`, also in the name of a subfolder. The window says so when you ask for something that needs it, and starts it again only with **Retry**. Writing, saving, building and finding in the project go on.
- In a paper with very many labels, TexLab returns only those that it thinks fit best. A few more letters help.
- A `\begin` alone, without any `\end`, is not underlined. The build reports it.
- When the name of an environment is changed at its beginning, its end keeps the old one, which is then underlined.
- Labels and environments made by your own macros are known only as far as TexLab understands them. What a macro numbers by itself cannot be told from the text, so the numbers may be old until the next build.
- Text composed by an input method gets no closing brackets.
- What is typed into a form that is still open, such as an entry for the bibliography, does not count as unsaved. If nothing else would be lost, the window closes without a question, and the form goes with it.
- Undo history is lost when the application or the project closes. It also is when an open Lean file is renamed or moved, or when a file gets a name that is not text; you are asked first.
- Mathematics in Lemma's messages is set by eXposition itself and not by TeX: fractions, roots, sums, matrices, superscripts and subscripts. What it does not know is shown as TeX. The equation in the demonstration is a picture made beforehand.
- Mathematics in your own messages is shown as you typed it.

**Security**
- Papers in LaTeX are compiled with your permissions and no sandbox. Shell escape is off. Open only papers you trust. Typst runs no programs, and what it may read ends at the folder of the project, apart from packages and fonts.
- Lean runs code from the project and its packages with your permissions as soon as a file is opened. Open only projects you trust.

**Interface**
- The theme does not follow Windows.
- The window is drawn with OpenGL where the driver can do that. If your driver shows something wrong, set the variable `WGPU_BACKEND` to `vulkan` before you start eXposition. It then takes more memory.
- There is no undo for moving files, by the menu or with the mouse. Deleted files can be restored from the Recycle Bin.
- Files cannot be dragged out of eXposition into another program.
- After a project was moved and found again with **Locate…**, its tabs come back where they were, but which parts of the window are shown, and the place on the pages, start anew.
- Open Lean files are not opened again with a project.
- A text that another window had when the project was opened comes back the next time among the other texts, not in the place that it had.
- The files are always on the left and the typeset paper on the right. Parts cannot be moved elsewhere or into windows of their own.
- Shortcuts cannot be changed.
- Two windows share the preferences. What was changed last counts at the next start.
- Between monitors with different scaling, the window may open in another place or size than it was closed in. This follows from reading the code and was not tried.
- F11 does nothing while you type in the source or to Lemma. The button above the pages always works.

## Not tested

- Lemma with a real account of OpenAI or Anthropic, and every download for programs and checks.
- Lemma over hours of use, or with conversations of hundreds of questions.
- macOS and Linux.
- Windows set to a display scaling other than 100%. The window was looked at with 125% and 150% set inside the application, which draws the same way, and a change of scaling is tested without a screen. Moving a window between two monitors of different scaling was not tried.
- Closing the window from the taskbar while it is minimized or behind others and something is not saved. It is told to come to the front with the question, which a test without a screen cannot see.
- A touchpad, and the side buttons of a mouse.
- Real scanned books, papers with hundreds of pages, and PDFs from many different programs. In a few of many automated runs of the wheel, some of its steps never reached the window; the cause was not found, and it did not happen again.
- Screen readers. Controls and messages have names, but none has been tried with one.
- Input methods for Chinese, Japanese or Korean, and symbols typed with AltGr. How AltGr reaches the editor was only read in the code.
- Other versions of TexLab than 5.26.0, and of Tinymist than 0.15.14.
- Papers in Typst by more than one real author, and packages for presentations. One thesis was tried, without the fonts it was made with.
- The version history over weeks of real work, in projects with more than 6,500 files, and with large figures. The passing of time was simulated.
- A disk that is really full, and a real power failure in the middle of a restore. The test for it cannot tell whether a disk keeps what it says it has written.
- MiKTeX, and TeX Live other than 2026.
- Making an index. MakeIndex is not installed on the machine used; only going on without it was tried.
- Printing on paper, and handing pages to a program that prints by itself.
- Bibliographies by real authors, and suggestions in their long papers. The large bibliography here was generated.
- Highlights and notes in published papers other than one, such as those of journals in two columns. The other papers here were made for the purpose with LaTeX. So was the page without text.
- Looking up papers behind a proxy, and what the registers do when they are really busy. Both were only imitated.
- In one of many automated runs of fast typing, a single `\` did not arrive in the text. The cause was not found. It did not happen again in several thousand more keys.
- Long work in Lean files that take long to check, and Lean versions other than 4.35.0 beyond a few minutes. 4.27.0 was tried in the window, 4.36.0 with a script. 4.37.1 was not installed.
- Links between a real thesis and a real development in Lean.
- A project in Lean by several people, with thousands of declarations of its own.
- More than two Lean projects at once, and long work in two.
- Long papers by real authors. Those here were generated.
- Manuscripts of many chapters by real authors. The long one here was generated, in English, and uses few packages. Projects on a slow disk.
- Deleting something larger than the Recycle Bin, which could empty the one of whoever tries it. It is refused before Windows is asked.
- Deleting folders to the real Recycle Bin, several files one after another, or anything when it is full, since that is done with the crate that Xvibecode uses too. Only the one text file named above was. The automated tests have a stand-in.
- Paths longer than 260 characters.
- Installation, and release builds on any computer but the one used here.
- Signing out or shutting down Windows during a request, and losing power.
- Two Windows accounts signed in at once.
- A paper on a network drive or in a synchronised folder.
