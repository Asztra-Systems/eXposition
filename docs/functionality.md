# Functionality

What the prototype does today. For limits and untested areas, see [capabilities.md](capabilities.md).

## Projects

A project is a folder. eXposition opens it in place and adds nothing to it. What it remembers about the project is in your own data folder.

Started without a file or folder, the window begins with these:

- **Resume** goes on with the project that was open last. The others are listed below it, each with the folder it is in. The cross takes a project off the list and leaves the folder alone. A project that is no longer where it was can be found with **Locate…**, or removed.
- **New paper** asks for a name, a place, and whether it is written in LaTeX or Typst. The next time, the language you took last is chosen. It makes one folder with a short `main.tex` or `main.typ` that compiles, and selects the place to begin writing. If there is something of that name already, nothing is changed.
- **Open folder** takes any folder: a paper, notes, or an empty one.
- **Open file** takes a paper, a PDF or a Lean file. A paper is opened with its folder. A PDF is opened alone, for reading.

Nothing is compiled, and neither Lean nor Lemma is started, before you choose. The menu at the project's name has the same choices, the last few projects and **Close project**. If you cancel or if something cannot be opened, the project you have stays open.

Leaving a project saves its files first. If something would be lost all the same, one question names it, and you can stay. Nothing of one project goes along to the next: no selection, no message, no pages.

### The main document

A paper can consist of many files, and LaTeX or Typst is given one of them. The list of files marks it with **main**.

- A file named when you start the application is the main document. So is the one you chose the last time.
- Otherwise it is `main.tex` or `main.typ` in the folder itself, or else the only file there that contains `\documentclass`, or that is written in Typst and that no other file includes.
- If there are several, you are asked which one, and none is compiled until you answer. You can also go on without choosing.
- A document in a folder below can be chosen with **Choose the main document…**, or with **Set as main document** in the menu of a file.
- If it is gone, the window says so and offers to choose another. It never takes another by itself.

Opening other files does not change the main document. LaTeX runs in the folder of the main document, so paths in `\input` count from there. In Typst a path counts from the file it is in, and one that begins with `/` from the folder of the project.

### Coming back

A project opens again as you left it: with its main document, its other texts and its PDFs, each in its place [beside the others](#beside-each-other), with the caret in each text, the page in each PDF, the folders that were open in the list, and the layout. If you were reading a PDF, it is in front again. A PDF is not read from the disk before you see it.

- **What is gone** is left out without a word, except the main document. eXposition does not wait for a drive that does not answer: the tab of the PDF is there, and goes once it is known that the file is gone. A file on a drive that was not connected has to be opened again too.
- **A text that another window has** is left out for now. It is open again the next time, with its caret.
- **Lean files** are not opened again, since each would start Lean. A row that had nothing else does not come back.

What you had written to Lemma and not sent comes back, with its cards and its place beside other conversations. The undo history does not.

## The window

The files are on the left, the work area is in the middle, and the typeset paper is on the right at full height. The work area has a tab for the main document, for every other source file you open, for every open Lean file and for every PDF opened for reading. Two files of the same name show the folder they are in. Tabs can stand [beside each other](#beside-each-other). Lemma can be shown below the tabs, or in their place.

Each of these can be put away and brought back with a key, with a button at the top right, or in the **View** menu. Something always stays: either the tabs or Lemma. Hiding, switching or resizing anything keeps the document, its undo history, the conversation, the unsent message, the caret and the reading position. It starts no build, no Lean and no request.

| Key | Action |
|---|---|
| Ctrl+B | Show or hide the files |
| Ctrl+M | Show or hide the typeset paper |
| Ctrl+J | Show Lemma below the tabs, or hide Lemma |
| Ctrl+E | Give Lemma the place of the tabs, or go back |
| Ctrl+I | Show or hide InfoView |
| Ctrl+, | Open or close Settings |
| Ctrl+P | Find a file of the project by name or path |
| Ctrl+Tab, Ctrl+Shift+Tab | Go to the next or the previous tab of the row |
| Ctrl+Alt+arrow key | Go to the document on that side |
| F6, Shift+F6 | Go to the next or the previous part of the window |
| Up, Down, Enter | Choose and open a file, while the list of files has the keyboard |
| Right, Left | Open or close a folder there |
| F2, Delete | Rename or delete what is chosen there |
| Escape | Close the menu, the question, the search for a file or Settings, give up a name, or leave a tab where it was |
| Ctrl+S | Save now |
| Ctrl+O | Open a PDF to read |
| Ctrl+Q | Quit eXposition and Lemma |
| Ctrl+Z | Undo |
| Ctrl+Y, Ctrl+Shift+Z | Redo |
| Enter, Shift+Enter | Send the message, or start a new line in it |
| Ctrl+Space | Suggest names |
| Tab, Escape | Take the suggestion, or close the list. Enter takes one that you went to with an arrow key |
| F12, Ctrl+click | Go to the definition |
| Alt+Left | Go back to where you came from |
| Ctrl+T | Find a statement of the paper by number, title or label. In a Lean file, find a declaration |
| Ctrl+Shift+L | Go from a statement to its proof in Lean, and back. While reading a PDF, look at the link before |
| Ctrl+Shift+F | Find text in the whole project |
| Ctrl+Shift+M | Find a formula in the whole project |
| Ctrl+Shift+H | Open or close the version history |

More keys for LaTeX and Typst are under [Writing](#writing).

**Where something is hidden, it says so.** If a build fails while the typeset paper is hidden, the status bar shows it, and a click there brings the pages and the errors. While Lemma works out of sight, the status bar shows **Lemma is working**. A file that cannot be saved shows that above its text and at the bottom left.

**Following something from behind Lemma.** When Lemma has the whole work area, a double-click on the page, an error or another file shows the tabs for the moment. The arrangement that is remembered stays as it was.

**Tabs** can be pulled to another place in their row, to another row, or to a side of what is shown, and keep their place when the file gets another name. Press Escape while you hold one, and it stays where it was and you go on typing where you were. A right-click on a tab opens a menu that does the same. The cross on a tab, or the middle mouse button, closes it, and you go on typing where you were. If that was in this document, you go on in the one that comes up. The main document has no cross and stays open until you choose another one. If there are more tabs than fit, the wheel turns the row. A name that is longer than the row is shortened.

**Borders** can be dragged, or moved with the arrow keys once the Tab key has reached them. Typing goes on where it was. A border stops where the documents beside it would get less room than they need. A text keeps the line at its top, however wide it gets, and moves only if the caret would go out of sight. At the first width it is where it was, unless you clicked or wrote in it after it had moved. In a small window the list of files gives way first. It goes away while there is no room for it, and Ctrl+B says so then. After it, the typeset paper gets narrower. The widths you chose come back when there is room again.

**InfoView** is about the Lean file that you used last of those that can be seen. It stays while you read a paper beside it. It is below the source when the typeset paper is shown beside it, and to the right when a Lean file was opened alone. The button in its header moves it. Without room beside the source it is below.

**A PDF or a Lean file without a paper** gets the window for itself, without a place for a typeset paper. Lemma is closed there until you open it with Ctrl+J. For a PDF the list of files stays closed, and only that file is read.

### Beside each other

Pull a tab to the left, right, upper or lower side of what is shown, and let go. While you hold it, you see the place that it would get. What you pulled moves as it is: the caret, the undo history, the page, and a note that you are writing, in which you go on typing. The menu of a tab has the same: **Split to the right**, **Move to the tabs on the left**, **One place to the right** and so on, as far as there is something there and room for it. A document gets at least 240 by 120 points, as long as the window has them for all. The gap between two documents can be dragged, and typing goes on where it was. When the last tab of a row is closed or moved, the others get its room.

**Which one is meant.** A click into a document, or one of its tabs, makes it the one you work with.

- Ctrl+S, the status bar, Ctrl+F, F3 and F11 are about that one. F6 leads to it and marks it.
- InfoView, its goals and what is pinned there are about the Lean file that you used last and can see, and the find bar is about the text that you used last and can see. A click into the paper beside changes neither.
- The list of files opens folders when you open or choose a document, not when you only click from one into another.

**Where a document opens.** Where it is open already. Otherwise a text opens with the texts, a Lean file with the Lean files or else with the texts, and a PDF with the PDFs, in the row that you used last. So a double-click on the page never covers the paper that you are reading. Without one of its kind it opens in the row you work in.

**Two PDFs at a time** draw their pages, besides the paper you write. A third one that could be seen shows its name and **Show here**. That draws it, and so does moving its tab, and of the other two the one that you used last goes on. A PDF that you open is always drawn.

### What is remembered

- **For each paper:** which parts are shown, how large they are, and where InfoView is. Two papers with the same file name are kept apart. A new paper starts with the usual arrangement. Lean files without a paper share one.
- **For the application:** the theme, the text size, and the window's place, size and whether it was maximized. It never opens minimized, in full screen or where no monitor can show it.
- **For each project:** what is open, what stands beside what, and how much room each has. See [Coming back](#coming-back).
- **Not remembered:** open Lean files.

**View**, then **Reset Layout**, gives the paper in front the usual arrangement, puts all tabs into one row and leaves everything else alone. **Restore appearance defaults** in Settings is for the theme and the text size.

The layouts and settings are in `preferences.json` in your data folder, the projects in `projects.json`. If a part of it makes no sense, that part starts anew. If a whole file is damaged, it is kept beside the new one as `preferences.damaged-1.json`, and the window says so once. If it cannot be written, everything else goes on.

If it is unclear where the tabs were, the texts and PDFs come back in one row. An earlier version of eXposition can use the same data folder. It finds the main document, the texts with their carets and the open folders, opens no PDFs, and leaves alone what it does not know. What you opened or closed there is open or closed here.

### Settings

They lie over the tabs until you close them with the cross, Escape or Ctrl+,.

- **Theme:** dark or light. The typeset pages and other PDFs keep their own colours.
- **Text size:** 10 to 24, for LaTeX, Typst, Lean and the conversation with Lemma. Zoom of the pages is separate.
- **Research:** whether **Look up** may ask Crossref, DataCite and arXiv. See [Add a paper to the bibliography](#add-a-paper-to-the-bibliography).

A change shows at once and is kept without a button. The caret, the selection and the undo history stay.

### Keys and buttons

A button that acts on the text leaves the caret and the selection there. After Settings or the menu is closed, typing goes on where it was. While something fills the whole screen, only its own keys, Ctrl+S and Ctrl+Q work.

One undo takes back what was typed in one place without a pause of a second. An edit of Lemma's that arrives while you type is a step of its own, between what you typed before it and after it.

## Files

- The list shows the folder of the project, folders first. LaTeX byproducts, and files and folders whose name begins with a dot, are left out. That includes `.git` and `.lake`.
- LaTeX, Typst and Lean files, `.md`, `.txt` and `.bib` can be edited, and PDFs can be read. Everything else is shown in grey. It is never read, but can be shown in File Explorer.
- What another program changed in the folder and in the files that are open appears when you come back to the window, or after **Refresh**. [Saving](#saving) says what happens if you have changed the same file.
- Rest the pointer on a file or a tab for its path.
- **Ctrl+P** finds files by parts of the name or path, such as `open pro` for `chapters/open/proof.tex`. Escape returns to where you were.

### Arranging files

**New file** and **New folder** put the new one into the chosen folder, or beside the chosen file. A name without an ending gets `.tex`, or `.typ` in a project whose paper is in Typst. The other actions are in the menu that a right-click opens: **Rename**, **Move to…**, **Delete** and **Reveal in File Explorer**.

- **Drag files in the list** to move them, several at once with Ctrl or Shift and a click. A label at the pointer says what would happen, and the folder that would get them is marked:

  | From | To | Does |
  |---|---|---|
  | The list | A folder of the same project | Moves. With Ctrl it copies |
  | The list | Another project | Copies. With Shift it moves |
  | File Explorer | A folder in the list, or the free space below it | Copies |
  | The list or File Explorer | The conversation with Lemma | Attaches, and changes nothing in your files |

  A file as the target means its folder. A closed folder opens when you rest on it, the list scrolls at its edges, and **Escape** calls it off. If a name is taken, you choose **Keep both**, **Skip** or **Cancel**. A long copy shows its progress and **Stop**. A source is removed only once its copy is complete.
- Nothing is ever overwritten. If the name is taken, or Windows does not allow it, the reason is shown and you can type another.
- An open file is saved before it is renamed or moved. It stays open where it was, and Ctrl+Z still takes back what you did before. A Lean file, or one whose new name is not that of a text, has to be opened again, which begins a new undo history. You are asked before that happens.
- **LaTeX and Typst files that refer to the old path are not changed.** The window says so. If the paper no longer compiles, the error leads to the line, and the last good pages stay until it is corrected.
- **Delete** asks first and then uses the Recycle Bin of Windows. If it is not certain that you could restore it from there, nothing is deleted, and you can go to it in File Explorer. That is so without a bin, with one that is switched off, too small or too full, in network folders and on removable media. If something cannot be deleted, it stays open as it was. If you type in a file while it is being deleted, or choose it as the main document, it stays open with its text, as [a file that is gone](#when-another-program-writes-an-open-file).
- The main document, and a folder that contains it, cannot be renamed, moved or deleted here while the paper is built from it. The window says so.
- A file that is in use by another program or another window is left alone, with the reason.
- Links to other folders are shown, but eXposition neither looks into them nor changes them.

## Saving

- The text is saved 400 ms after you stop typing, and at least about every 2 seconds while you keep typing.
- Saves run in the background. If you type during a save, the newer text is saved next. A build that is running makes way for a save, and starts again with the new text.
- A save replaces the file in one step, so another program never reads half a file. Line endings, a byte order mark, and the file's permissions and attributes are kept. If another program writes the file at the same moment, its version stays and you are asked. While another program holds the file, a save waits for up to about half a second.
- Closing the window, quitting and leaving a project save everything first. If something would be lost all the same, one question names it: each file and each PDF with a note that cannot be saved, and a message to Lemma that you have not sent. Of many files it names the first four and counts the rest.
- In that question, **Stay** and Escape keep everything as it is. **Discard and close**, **Discard and quit** or **Discard and leave** tries to save once more, and asks again if something would be lost that was not named. Closing the window a second time, or double-clicking its button, answers nothing and discards nothing. What you discard is not [offered again](#when-a-file-cannot-be-saved).
- This question takes no click in its first half second, so a double-click on its answer does not answer the one that follows. Keys count at once.
- If the window is minimized or behind others when you close it from the taskbar or quit, it comes to the front with the question.
- The window stays open while a restore writes files. If a form is open, such as that of a new paper, and something would be lost, the window says so. Finish the form or cancel it first.
- A file can be open in one window at a time.
- All of this holds for chapters, notes and Lean files as well. Ctrl+S and Ctrl+Z belong to the file that has the keyboard.

### When another program writes an open file

You see its version as soon as you come back to the window, or after **Refresh**, and the foot of the file list says so for a while. This is one edit, which you can undo, and nothing is written. The caret, the selection and the view stay at their text. The paper is typeset again.

- **If something of yours is not saved yet**, you are asked instead, and autosave stops for this file. **Keep mine** writes your text. **Use theirs** takes the other version, which you can undo.
- If the other version is no text in UTF-8, you are asked as well. It cannot be taken, but yours can be kept.
- If the lines of the other version end otherwise, as after a conversion between Windows and Unix, the file is read again in the same place. Its undo history begins anew then. While Lemma works on this paper, that waits until you choose **Use theirs** later.
- **If the file is gone**, nothing is saved until you decide, and an empty place is not filled without your word. **Write it again** puts it where it was, unless something else is there by now. Then you are asked about that. **Save a copy…** writes the text to another place. If you had changed nothing since it was last saved, you can also close its tab, or bring the file back from the [version history](#version-history). If the file comes back as it was, saving goes on by itself. That is noticed while you type and when you come back to the window.

### When a file cannot be saved

The reason is above the text. It is tried again after 2 seconds, then less and less often up to every 30 seconds, as soon as you come back to the window, and with **Try again**.

As long as your text cannot reach its file, for this reason or because you are asked, it is kept in your own data folder as often as it would be saved. When you open the file again after a crash, a line above it offers what was never saved, with the time it is from. **Bring it back** puts it into the file as one edit, so that undo shows what was on disk. **Discard** deletes it. It stays there until you have chosen, also when you go on writing. If you rename or move the file here while the offer is open, it goes along.

A file whose lines end with a single carriage return, as on very old computers, can be read. The first save makes other line ends of them, which is said when the file is opened. The version before stays in the history.

## Version history

While you write, eXposition keeps earlier versions of the whole project. Nothing has to be switched on, and Lemma is not needed. The project is kept as it was found before anything is written into it.

Open the history with the clock at the top right, with **History** in the menu of the project or of **View**, or with Ctrl+Shift+H. It covers the window and changes nothing below it: tabs, caret, unsent message, layout and page are as you left them when you press Escape.

### When there is a version

- What you write is gathered for up to five minutes and becomes one version. Closing the project or quitting ends it sooner.
- An edit of Lemma's has a version of its own, and what was there right before it is one too. This also holds when the window is closed.
- What another program changed is noticed when the project is opened, when you come back to the window, and when the history is opened. It is marked **Another program**, even if it was you with another editor.
- Each version says who changed what: **You**, **Lemma**, **Another program** or **Restored**. If that is not known, it says **Unknown**.

A version names all files of the project that are kept, not only the open ones. Those are the files you can edit here, further files that LaTeX and Typst projects are written in, and those that say how a Lean project is built. Figures, data and any other text that the paper prints, such as a Makefile or the output of a program, are kept if the paper uses them and they are not larger than 8 MB each and 128 MB together. A name that a function of the paper puts together is known once the paper has compiled; the file is then added to the versions it was there for. A source may have 16 MB. Not kept are hidden files and folders, what programs generate or install, anything behind a link, and files whose names suggest a password or a key. If something the paper needs is not kept, the version says so.

### Look at a version

The versions are listed by day, the newest first. **All**, **You**, **Lemma** and **Named** say which ones are shown. The arrow of a version lists its files.

- **Manuscript** shows its pages. They are typeset again from the files of that version, in a folder of its own and with the same compiler, so your paper and its pages are not touched. The page and zoom you had are kept. If something was not kept, it is named and never taken from today's project.
- **Files** shows the text of each file and whether it is the same today. It can be selected and copied, not edited.
- **Compare with now** puts the pages of today beside the earlier ones, or marks the lines that differ in a file. F3 and Shift+F3 go from one change to the next. Escape first clears a selection, then ends the comparison, then the history.

If a version cannot be typeset, or there is no LaTeX or no Typst for it, you see the reason and the files.

### Keep a version

**Name…** beside **Now** gives the project as it is a name, such as “Before the rewrite”. A version with a name is kept until you remove the name, under **More**. With **Preserve compiled PDF** its pages are kept as well, byte for byte. Otherwise they are typeset again whenever you look, by the LaTeX that is installed then.

### Go back

- **Restore file…** brings back one file. **Restore version…** brings back every file of that version that is different now. A file that was deleted and is there again under the same name is the same file, so what it was before can come back to its place.
- Before anything is written, you see which files are replaced and which return. What is there now is kept as **Before restore**, so you can go forward again.
- Nothing is deleted or moved. If the project has files that the version did not have, or files that were moved since, the window names them and offers a new folder instead. Single files can still be brought back.
- An open file changes in its tab, as one step for undo. Its line endings may differ from today's; then it is opened anew. If it cannot be read, it stays open with the text it had, the window says why, and you are asked whose version stays.
- If Lemma is at work in the project, you can wait or stop it. If the changes of both of you would go, the question says so.
- If a file changed since you were asked, nothing is written and you see the new list.
- **Recover to new folder…**, under **More**, makes a separate project from the version and leaves this one alone.

If the window or the computer stops in the middle of a restore, you are told when the project is opened again, with the files that are back and those that are not. You can go back to before the restore, leave it so, or recover the version to a new folder.

If another program holds one of these files at that moment, eXposition cannot tell whether it was brought back, and says so. What was there before the restore stays protected, and you are asked again the next time the project is opened.

### Where it is, and how much is kept

All versions are in `history.db` in your own data folder, never in the project, in exported sources or online. The same contents are stored once and compressed.

- Of the last day every version is kept, of the last week one for each hour, of three months one for each day, and one for each week before that. Versions with a name, the newest one and what the last restore replaced always stay.
- All projects together may take 512 MB. Beyond that the oldest go first. Every version keeps the files that changed whole, so a long paper in one file fills this sooner than one in chapters. [Measurements](capabilities.md#speed) are with the capabilities.
- **What you delete from a project stays in its history** for that time. So does text you removed because it was private. To be rid of it, quit eXposition and delete `history.db`, with `history.db-wal` and `history.db-shm` if they are there. That removes the versions of all projects, also those with a name, and changes no project.
- If the history cannot be written, for example because the disk is full, you are told once. Editing and saving go on. Nothing is restored unless what is there now can be kept first.

The history is no backup: it is on the same disk as the project.

## Writing

This is about LaTeX. What is different in Typst is under [Typst](#typst).

LaTeX and bibliography files know the names in your paper: labels, citations, commands, environments and files. They come from [TexLab](https://github.com/latex-lsp/texlab), a program of its own that you install. It starts with the first question about a source, looks at the text on the screen, saved or not, and ends with the project. A PDF, a Lean file or the start view never starts it.

| Key | Action |
|---|---|
| Ctrl+Space | Suggest what fits at the caret |
| Up, Down, then Enter or Tab | Choose a suggestion and take it. Escape closes the list |
| F12, Ctrl+click | Go to the definition of a label, a citation, a command or a file |
| Shift+F12 | List where it is defined and used |
| Ctrl+T, Ctrl+Shift+O | Find a statement, or show the outline of the paper |
| Alt+Left, Alt+Right | Go back or forward |
| Ctrl+Enter | Show this line in the typeset paper |
| F5 | Compile the paper |
| Ctrl+G | Go to a line |
| Ctrl+F, Ctrl+H | Find, or find and replace, in this file |
| F3, Shift+F3 | Next match, match before |
| Ctrl+Shift+F | Find in the project |
| Ctrl+Shift+M | Find the formula at the caret, or one that you type |
| Ctrl+D | Select the word, then the next same one as well |
| Escape | Back to one caret |

A right-click in the source offers most of these.

### Suggestions

- `\ref{` lists the labels of the paper with what they stand for, such as **Proposition 2 (Closed endpoint)**. Type a part of the label, the title or the number.
- **A number is shown only while it is right.** It comes from the last build. Once you add, move or remove something that is numbered, names stand without numbers until the next good build.
- `\cite{` lists author, title and year. Type a part of the key: author and title are shown, but not searched. The reference of the chosen one is below the list.
- Labels of other documents in the folder come last and say **Not in this paper**.
- `\begin{` adds the end of the environment when you take a name. So does Enter after a `\begin{…}` that has no end yet. If it is not certain that an end is missing, none is added.
- Brackets, braces and `$` get their other half where nothing stands in the way. Typing the closing one steps over it, and Backspace between the two removes both. In a pair that was just put in, `[0,1)` can be typed as it is.
- With several carets, what you type is only that: no suggestions and no brackets.

Each of these is one step for undo.

### Finding the way

- If a name is defined in two documents that share a chapter, the one being built decides. If that does not settle it, you are asked.
- Rest the pointer on a reference, a citation or a mistake to see what it is.
- The outline has the sections, results, proofs and labelled equations in the order of the paper, whatever file they are in. It is described with [finding statements](#find-a-statement-and-where-it-is-used).
- **Show in manuscript** keeps the zoom. If the line has no place on the pages, or the pages are older than the line, it says so.
- What you do next counts. If you type or click before an answer is there, it is dropped.

### Find and replace

Small and capital letters, whole words and regular expressions can be switched on in the bar. In a replacement for a regular expression, `$1` is the first group, and `\$` is a dollar. **Replace all** is one step for undo. A pattern that is not valid is explained in the bar, and changes nothing.

Finding in the project looks through LaTeX, Typst, Lean, bibliography and text files, as they are on the screen or else on disk. It shows the first 500 places and changes nothing. It needs no TexLab. **$x$** at the end of the field looks for a [formula](#find-a-formula) instead.

### Mistakes

An undefined reference or citation, a label that is there twice, and an environment that ends under another name are underlined as you write. What LaTeX itself says is above the pages, as before.

### Without TexLab

Everything else works: typing, brackets, find, go to a line, find in the project, find a formula, saving, building and **Show in manuscript**. So do the previews of links in the pages. Statements and references cannot be looked up. Suggestions stay away without a message. Only when you ask for something that needs TexLab, the window says what is missing and offers **Retry**. It is the same if TexLab ends by itself, as it does in folders with `[`, `]` or `^` in their path. It is never started again without you.

## Typst

A paper in Typst has the same window, the same keys and the same pages as one in LaTeX. These things are different.

### The pages follow the text

- **Each letter is typeset as you type it**, saved or not, in all open files together. While one text is typeset only the newest one waits, so nothing piles up. The page, the zoom and the caret stay where they are.
- If you type faster than a long paper can be typeset, the pages may be one or two letters behind. If they have to be older than that they are marked.
- **While the text cannot be typeset**, as with a `$` that has no end yet, the last good pages stay. The sign above them turns grey at once and has a clock instead of a tick, also at the bottom left. Nothing moves, since this happens at every open bracket. Once you pause for 0.7 seconds, the pages are marked as from an earlier revision, with the reason and its place above them, and the place is underlined in the source. If you type on without a pause, the sign says **Out of date** after three seconds. The pages are never exported as if they were current without a question.
- The figures, bibliographies and chapters that are not open are read from the disk. What another program changed in them appears when you come back to the window or press **Refresh**.
- Fonts come from Windows, from Typst itself, and from the files of the project.
- **Packages are not fetched.** One that is not on your computer is named in the error. Typst's own program fetches it when it compiles the paper once.

### Between the page and the source

- A double-click puts the caret at the very letter that was clicked, in its own file. What you typed since is accounted for. If the pages change between the two clicks, the ones you saw at the first are meant.
- What Typst makes by itself, such as numbers, leads to what it was made for or says that it has no place in the source. Nothing moves then.
- Ctrl+Enter shows a line on the page, and all of the equation it is in.

### Writing

- After `@` the list has the labels and the entries of the bibliography, with what they stand for. Chapters that are not open count, and so does text that is not saved. So do labels made a moment ago, and those of a paper that cannot be typeset. Type a part of the label or of the title.
- After `#`, and in formulas, the list has functions, variables and symbols. These come from [Tinymist](https://github.com/Myriad-Dreamin/tinymist), a program of its own that you install. It starts with the first such question and ends with the project. Without it these suggestions stay away, and all the rest works.
- In `#include "`, `image("` and `bibliography("` the list has the files that fit.
- F12 and Ctrl+click go to a label, an entry of a bibliography, a file, or a function of yours. Shift+F12 lists where a label or a citation is used, and Ctrl+Shift+O and Ctrl+T show headings, labelled equations, figures and other results over all files. Numbers are not shown in these lists. A label that a function of the paper makes is not found; F12 says so.
- Brackets and quotes get their other half, and `$` too. A space after `$` puts one on both sides, for a formula on a line of its own.
- **Find a formula** is for LaTeX. In a paper in Typst the window says so.

### Compiling, export and history

The menu above the pages has no choice of compilers. **Export Typst source…** saves the files that the paper was made from. Packages that everybody can get are not in it. If the paper uses a package that is only on your computer, its files are listed before you go on. The history, restoring, reading and printing are the same as for LaTeX.

If the program that typesets ends by itself, it is started again with the next change. If it is missing, or if Typst cannot get to an end, the window says so, and you can go on editing and saving.

## The paper

This is about LaTeX, except where it says otherwise. The pages of Typst are described [above](#typst).

- Saving the main document, or a file that it is made from, starts a build in the background. It always builds the main document: a chapter is never compiled alone. Edits made during a build lead to one more build, of the newest text. Saving a note that the paper does not use, or going to another tab, builds nothing.
- **What the paper needs is found out from the paper.** Cross-references, the table of contents and other lists are brought up to date in the same build. If the paper has a bibliography, BibTeX or Biber runs when the bibliography or a citation changed, and only then. An index is made with MakeIndex.
- Bibliographies, figures, included chapters and your own styles count as part of the paper. If one of them changes, also in another program, the paper is built again when you come back to the window or press **Refresh**.
- Generated files go to `%LOCALAPPDATA%\eXposition Native`, or to the folder that `EXPOSITION_STATE` names, not beside your paper.
- The same text is compiled once, whether the window or Lemma asks for it. Opening a paper again uses the last result if every file it was made from is unchanged. F5 and the arrow above the pages always compile.
- If a build fails, the last good pages stay, marked as from an earlier revision, with the errors listed. Clicking an error opens the file it is in, at its line. The pages are also there when you open a paper that does not compile, but they lead to no source until it does.
- A late result never replaces a newer one. Pages and their link to the source always change together.
- After a build the page stays where you were reading.
- The pages are read like any other PDF. See the next section.

### Compiling

The state of the paper is above its pages: **Built**, **Compiling** if it takes longer than half a second, **Build failed**, **Out of date**, or how many things are **unresolved**. A click there opens a menu.

| In the menu | What it does |
|---|---|
| What is unresolved | References, citations and files that were not found, fonts that are not on this computer, and characters that a font does not have. A click leads to the place, if there is one. In Typst a missing font counts once, however often it is asked for |
| Compile now (F5) | Compiles, also if nothing changed |
| Stop compiling | Ends the run. The last pages stay and count as out of date until you save a change in a LaTeX or bibliography file, or compile again |
| Compile automatically | On at first. If it is off, saving compiles nothing: the pages are marked as out of date until you press F5 |
| pdfLaTeX, XeLaTeX, LuaLaTeX | The compiler for this paper. It is remembered for the main document. If you never chose, a line at its top such as `% !TeX program = xelatex` decides, and otherwise it is pdfLaTeX |
| Recompile from scratch | Forgets what earlier runs left and does everything again |
| Compiler output… | What the programs printed, from the first error on. **Copy** takes all of it |

Warnings about spacing and the like are not shown; they are in the output. If an error says that a package needs XeLaTeX or LuaLaTeX, a button beside it changes to that compiler.

If a build fails, and the files of an earlier build could be the reason, it is tried once more without them. That is so after you change the way to cite, for example.

### Export and print

These are in the same menu, and in the menu at the project's name.

- **Export PDF…** saves the pages where you choose.
- **Export LaTeX source…** saves a ZIP archive with the main document and every file of the project it was made from: chapters, bibliographies, figures, your own styles. Nothing else in the folder is taken along, so data, notes, hidden files and generated files stay out. Files outside the project are listed first, and are not in the archive. That goes for LaTeX packages of your own too.
- **Print…** hands the pages to your PDF program. If that program has no command for printing, the pages open in it, and you print from there.
- **Reveal PDF in File Explorer** shows a copy of the pages in your data folder.

All of them wait until your last changes are saved and compiled, so they never use an older version without a word. If the paper changes before they are ready, nothing is exported and you are told. If something is unresolved, or if the paper does not compile, you are told what and where, and decide whether to go on. With a paper that does not compile you get the pages of the last version that did, and the question says so. In Typst these are the pages you see.

If a paper does not compile, it may stop before it has read everything. **The archive of its sources may then lack files.** You are told so before, and again when it is saved, and the archive has a note, `INCOMPLETE.txt`, that says it to whoever opens it. For Typst the files that the last good version needed are added, and those that are named in the text. A name that the text puts together itself is not found.

#### The dialog for saving

If there is something to decide, you are asked first, and the dialog of Windows comes after. It does not hold up the window: you can go on writing while it is open.

| What happens | What you get |
|---|---|
| **Cancel** or Escape in the dialog | Nothing is written, and nothing is said |
| The name is there already | Windows asks. **No** goes back to the dialog, and the file stays as it is |
| A name without an ending | It gets `.pdf` or `.zip`. If that name is taken, Windows asks too |
| You type while it is open, or another program changes a chapter | The text of the moment when you press **Save** |
| The paper stops compiling while it is open | You are asked after **Save**. **Cancel** writes nothing |
| You chose **Export the earlier version**, and repair the paper while it is open | The repaired paper |
| You chose **Export the earlier version**, and it is still broken | The earlier pages. The message at the end says that they are |
| You open another project, or close this one, while it is open | Nothing is exported, and you are told |
| The file is open in a program that locks it | Nothing is exported, and the file stays as it is. You are told |
| You choose Export again while it is open | A second dialog. Each saves what you give it |
| You close eXposition while it is open | The dialog goes too, and nothing is written |

The dialog can lie behind the window if you click there. It is still open, and Alt+Tab brings it back.

### Without some of the programs

LaTeX is looked for on `PATH` and in the usual places of TeX Live, MiKTeX and TinyTeX, and is never installed or changed. Only the compilers that are there can be chosen. If latexmk, its Perl, BibTeX, Biber or MakeIndex is missing, the paper is compiled without its bibliography or index, and the menu says which program is missing. Without any LaTeX, writing, saving, Lean and reading PDFs go on.

## Reading

The typeset paper and every other PDF are read in the same way. Each has its own place, zoom, layout, search and way back, and none of them moves another.

A PDF that is not your paper is only read. Nothing is written to it or beside it, also when you [mark something in it](#papers-you-refer-to). It opens in a tab next to the source, or [beside it](#beside-each-other), with its controls above its pages, so the typeset paper stays in view. Choosing a file again that has changed since reads it again and keeps the page.

| Key | Action |
|---|---|
| Wheel, touchpad, arrows | Scroll |
| Space, Shift+Space, Page Down, Page Up | Scroll by most of the view, or turn the page |
| Home, End | Go to the beginning or the end |
| Ctrl+G | Type a page number |
| Alt+Left, Alt+Right, or the side buttons of the mouse | Go back or forward |
| Ctrl+wheel | Zoom at the pointer |
| Ctrl++, Ctrl+- | Zoom in steps |
| Ctrl+0, Ctrl+1, Ctrl+2 | Fit the page, actual size, fit the width |
| Ctrl+F | Find |
| Enter, Shift+Enter, or F3, Shift+F3 | Next match, match before |
| Ctrl+Shift+O | Contents |
| Ctrl+L, Ctrl+Shift+L | Look at where the next link in view leads, or the one before |
| F11 | Full screen |
| Ctrl+C | Copy the selected text |
| Escape | Put away what is in front: a menu, the search, full screen, the selection |

These keys belong to the pages that were clicked last. After a click elsewhere, Ctrl+F, F3 and F11 still reach the PDF that you work with in the tabs, or else the typeset paper. While you type in the source or to Lemma, all keys belong to the text, and Ctrl+F finds in the source.

- **Rest the pointer on a link** to see where it leads: the theorem, the equation or the entry of the bibliography, drawn from the page itself, with the number of that page. You stay where you are. The pointer can go into the preview, and **Go there** follows the link, as a click on it does. A link that names only a page shows the whole page.
- **Without the mouse**, Ctrl+L shows this for the first link in view. Ctrl+L again, Tab or the arrow keys go to the next, Shift+Tab to the one before, Enter follows the link and Escape puts the preview away.
- **Links** inside the document are followed with a click, also on either page of a spread. The line they lead to lights up briefly. Dragging across a link selects its text. Links that lead out of the document, to websites, files or programs, do nothing.
- **Back** returns to the exact place, zoom and layout from which you left. Links, headings from the contents, page numbers, searches and long ways with Home and End can be taken back. Scrolling and zooming are not steps of their own. All matches of one search count as one step.
- **Find** ignores capitals and accents, and finds words divided at the end of a line, ligatures, and formulas whatever their spacing. It starts from the page you are reading and goes round at the end. Pages without text are counted, and a scanned paper says that there is no text to search.
- **Contents** shows the headings that the document brings along, with the one you are at marked. A document without them has no such button.
- **Layouts:** continuous, single page, two pages, and two pages with the first one alone, as in a book. Zoom goes from 25% to 500%.
- **Full screen** shows one paper on the whole monitor. Its controls appear at the top when the pointer goes there. Leaving it brings the panes back as they were, on the page you reached.
- **Dragging** the margin or with the middle button moves the page. In a narrow pane, the buttons for contents and full screen go into the menu under the percentage.
- **Your place** in each PDF is kept in your own data folder: page, zoom and layout. A PDF whose content has changed opens at its beginning, with the same zoom and layout.
- A file that is damaged or protected by a password says so and can be tried again.

In your own paper, a right-click offers [more](#finding-mathematics-in-a-paper), and the way back survives a rebuild: each place is carried to the new pages, and one whose text is gone is left out.

## Papers you refer to

A paper that your bibliography names can be linked to its PDF. From then on, a citation leads to it, and what you mark in it is kept for this project.

| Key | Action |
|---|---|
| Ctrl+F12, on a citation in the source or on the pages | Open the paper |
| Ctrl+F12, in that paper | Return to where you were writing |
| Ctrl+H | Highlight the selected text |
| Ctrl+Shift+N | Highlight it and write a note, or write a note on the page if nothing is selected |
| Ctrl+D | Bookmark the page, or take its bookmark away |
| Ctrl+Shift+B | List the marks |
| Ctrl+Z | Take back the last mark, or bring back the one that was removed |
| Ctrl+Shift+C, in the source | Find a paper to cite, or add one |

All of them are in the menu of a right-click too.

### From a citation to the paper and back

- **The first time**, you choose the PDF. The file stays where it is and is not changed. Nothing is guessed from a printed number such as [7], and nothing is looked for on your disk.
- If a citation names several works, you are asked which one. If a key is in no bibliography of the paper, or is there twice, the window says so.
- **Return to writing**, the bent arrow at the right end of its row of tabs, brings back the file, the caret, the selection and the place of the text in the window in one step, however far you read. Alt+Right goes to the paper again, and Alt+Left goes one step at a time. With the text and the paper [beside each other](#beside-each-other), a click into the one and back into the other is no such step.
- If the entry stands for another work than when it was linked, you are asked whether the PDF is still the right one.
- If the PDF is gone, you are asked where it is now. A file with other contents is only taken if you say that it is another version.

### Marks and notes

- **A highlight** covers the lines of a selection, in one column or over several pages. A click on it opens its note. **A bookmark** is for a page, and is apart from the contents that the author of the PDF made. A page without text, such as a scanned one, can have bookmarks and notes.
- In a low pane a note lies over the controls above the pages as well. If there is still no room, the title and the buttons of the note are left out. Escape closes it.
- A note is saved while you type. If it cannot be saved, it says so and why, and keeps your text. If another window changed the same note, it says so too, and nothing is overwritten: **Keep both** puts the two texts together. A note on a page that is left empty goes away again.
- **The PDF is never written to**, and nothing is put beside it. Marks are in your own data folder, in `references.db`. Each project has its own, and so has a PDF that is read without a project.
- They are for papers by others. The typeset pages of your own paper have none, since they are made anew with each change.
- A paper that you rename or move within eXposition keeps its marks, and is read on where it was. If the folder of a project was renamed or moved elsewhere, it is recognised by the PDFs in it and by what it cites, and you are asked whether its notes come along. Until you answer, the question comes back each time you open the project. Notes that the project has already are kept beside them.

### When the PDF has changed

Marks belong to the contents of a file, not to its name. If the file was replaced by another version, none of them is drawn on the new pages by itself. The window says how many there are, and **Review** lists each with its old text and note:

- It looks for the same words, and shows on which page they are and whether the text around them is the same. If there are several places, the most alike come first.
- A passage in which something changed, such as a number or a letter in a formula, is said to be changed. Small and capital letters count.
- **Show** goes there. **Attach here** puts the mark there, and only then. **Attach to selection** takes what you selected yourself: select the passage, then open **Review** again. From then on the mark is known by these words, and they are the ones to look for in a later version.
- If the words are gone, the mark stays in the list with its text and its note until you remove it.

A copy with the same contents is recognised, and you are asked before the marks are used for it.

### Cite a paper

Ctrl+Shift+C lists the bibliographies of the paper. Type parts of the author, the title, the year or the key, in any order. Each row shows the key and the file it is in. Text that is not saved counts, and so do chapters that are not open. This needs neither TexLab nor Tinymist.

- **Enter** cites the paper at the caret, with the command that this source uses most, or with `@key` in Typst. If the caret is in a citation already, only the key is added, or put in place of one that does not exist. If a bibliography of the paper could not be found or read, a key is only replaced if it is the beginning of the new one, since it may be there. Notes such as `[Thm.~2]` and all other keys stay as they are.
- In Typst, a key that is also the label of something in the paper is cited with `#cite(<key>)`, so that it cannot be mistaken.
- A key that is there twice, one that differs from another only in capitals, and an entry that is not finished are marked. So is a bibliography that the paper names and that is not there. What you had begun to type in a citation is in the field when the list opens.
- **Ctrl+Enter** opens the PDF of the chosen paper.

### Add a paper to the bibliography

Enter a DOI or an arXiv number in the same field, also as a web address, and choose **Look up**. Without a number, **Write an entry…** begins with an empty one.

- **Only the number is sent**, and only then: to Crossref, and to DataCite if Crossref does not know it, or to arXiv. Your text, your notes, the names of your files and your address are not. There is one request at a time to arXiv, with three seconds between two. **Settings**, **Research** switches all of it off.
- The answer has to be about the number that was asked for. With `1706.03762v1` the entry is for the first version alone. Without `v1` it is for the preprint in all its versions, and the newest is named.
- You see the entry in BibTeX, the file it goes to, and anything that is in the bibliography already: the same paper, another version of it, or one of the same title. Everything can be changed before it is added. What came from outside is written as plain text: a backslash in a title is printed and does nothing.
- **Add to bibliography** and **Add and cite** put the entry at the end of the file. Everything that was there stays as it is, to the byte. The entry and the citation are undone one after the other, each in its own file.
- If the paper has no bibliography yet, you see the lines that are written for it, and the name of the new file, before anything is made.
- If the number is unknown, the register is busy or there is no network, the window says which, and nothing is changed. The same goes for closing the window or opening another project meanwhile. If the name of the bibliography comes from a macro, or if it is on the internet, the window says that it cannot be followed and writes nothing.

## Between the page and the source

- Drag across text on the page to select it. The selection joins your next message to Lemma, with its file and its source lines, as the text reads now. The **×** beside it leaves it out.
- A selection in another PDF joins your next message as well, with its page. It is bound to that version of the file.
- Double-click a passage to open the file it comes from and show its source, highlighted for a moment. If you have edited that file since the build, the place is moved along with your edits.
- If a place on the page has no certain source, nothing in the source moves. The window says why: the text is generated, the file is outside the project, or the pages are older than the source.

## Finding mathematics in a paper

These work from the source and from the pages. A right-click on the pages offers what fits there. The results are in one list over the window, with a line of the source, the file and line, and the page. Below the list is the chosen place as it looks on the page.

- **Enter** goes to the page if you began on the pages, and to the source if you began there. Ctrl+Enter, or the other button, goes to the other one. The way back is Alt+Left in the pages or in the source.
- Nothing is opened, moved or compiled before you choose, and what you have not sent to Lemma stays. Escape returns to where you were.
- Files need not be open. Unsaved text counts.
- If the pages are older than the source, the place is looked up through your edits. If it is not on the pages, only the source is offered. If a file changed since it was listed, nothing is opened and the window says so.

### Find a statement, and where it is used

**Ctrl+T** lists sections, theorems, definitions, labelled equations and proofs, wherever they are. Type a part of the title, the label, or the number: `3.7` puts Theorem 3.7 before Theorem 13.7. **Statements**, **Definitions**, **Equations** and **Proofs** narrow the list. Numbers come from the last build. While they may be wrong they are left out, and the list says so.

**Shift+F12**, or **Find references** in the menu and in a preview, lists the places in the paper that refer to a statement by its label with `\ref`, `\eqref`, `\cref` with one or more labels, `\autoref`, `\pageref` and others that TexLab knows. Its definition comes first. On the pages, point at the statement, at a link to it, or select some of its text.

- A reference is found by its label, not by its number. After new theorems shift the numbers, the same places are found.
- A number that was typed by hand is not a reference and is not listed. Neither is `\hyperref[label]{words}`, nor a use through a command of your own that contains `\ref`. The list says so below its count. The previews of these links work.
- If what you point at has several labels, you are asked which one is meant. If it has none, the window says so.
- Uses in documents that are not part of this paper come last and are counted apart.

### Find a formula

This is for LaTeX. **Ctrl+Shift+M** with the caret in a formula, or **Find this formula** on the pages, looks for that formula in all LaTeX files of the project. Without a formula at the caret you get a field to type one in. Part of a formula can be selected first.

It compares how formulas are written, not what they mean. These make no difference:

- the delimiters: `$…$`, `\(…\)`, `\[…\]` or an environment such as `equation` or `align`,
- spaces, line breaks and comments, and the commands `\,` `\:` `\;` `\!` `\>` `\ ` `\quad` `\qquad` `\enspace` `\thinspace` `\medspace` `\thickspace` `\negthinspace` `\space`,
- braces around a single symbol: `x^{2}` is `x^2`,
- `\displaystyle` at the beginning, and labels, tags and `\nonumber`.

Everything else counts. `a+b` is not `b+a`, `x` is not `y`, `x_0^2` is not `x^2_0`, `a=b` does not find `a&=b` in an alignment, and a macro of yours is found only as you wrote it, not by what it stands for.

Formulas that are the same as a whole come first, then those that contain it. A part is found only where it stands on its own: `x` is not found in `x^2` or in `\max`, and `2` not in `12`. Files that are not part of the paper come last. While a formula you type is not complete, the list says so and waits.

## Lean

Lean runs as `lake serve` in the Lake project that contains the file. It starts with the first Lean file you open. Opening a paper or looking through the files starts nothing. One server serves all files of a project, and it reads what is in the editor, saved or not. It ends with the window, or once no file has needed it for a minute. The next file starts it again.

Before it starts, the project is checked: the Lean version it names is installed, its packages are there at the revisions its manifest names, and Mathlib has its compiled files. If something is missing, InfoView says what it is and which command provides it. eXposition does not run that command. A package whose revision cannot be read from its Git folder counts as missing, because Lake might fetch it. The file can be edited all the same. **Try again** checks once more and sends Lean the text as it is by then.

**InfoView** follows the caret:

- Inside a proof by tactics, it shows the hypotheses and every open goal.
- At a term, it adds the type that Lean expects there.
- Below them are Lean's messages about the whole file, with those at the caret highlighted. Clicking the line number of one goes to its place.
- If there is little room, what is pinned, the list of what is unfinished and the messages get shorter, and each can be scrolled. The goals at the caret keep a few lines.
- It tells apart that Lean is starting, that it is still checking, that there is no goal at this position, that no goals remain, and that Lean is unavailable. An answer that belongs to an older text or another place is dropped.
- Its text can be selected and copied, and the button at the top copies the goals.
- It can be closed, or moved beside the source. That is remembered for each paper.

### Look into a goal

Every part of a goal can be asked about: a name, a number, an operation or everything in a bracket. Resting the pointer on a part or clicking it shows its type and its documentation. What the card shows can be clicked in turn, and **Back** or Escape goes one step back. **Definition** opens where it is defined, **Copy** takes the text. Resting never moves the caret or the keyboard, and dragging selects text as before.

With the keyboard: F6 goes to InfoView, the arrow keys move through the text, and Enter shows the part at the caret. Up and Down in the card take more or less of the expression, F12 goes to the definition, and Escape goes back to the goal and then to the source.

**Ctrl+Shift+P pins the place of the caret.** Its goal stays above the one at the caret and is asked for again after every edit. The same key unpins it, or pins another place. There is one pin. It goes when what it stands at is deleted or its file is closed.

If the Lean of a project does not offer this, the goals are shown as text, and InfoView says so.

### Suggestions and what is not finished

- **Ctrl+.** lists what Lean offers for the line of the caret, such as the result of `simp?` or `exact?`, with the text each one replaces. **Use…** beside a message does the same for that message. Enter takes one, Escape closes the list. It is one edit and one undo, and Lean checks the file again. An offer made for an older text, for another file or for more than one file is refused.
- **Unfinished**, below the goals, lists every `sorry` and `admit`, and where `#exit` or `stop` ends the checking. F8 goes to the next, Shift+F8 to the one before. Words in comments and strings are not counted. While Lean still checks, the list says **so far**. An empty list says only that nothing in this file is marked, not that anything is proved.

### Find the way in Lean

- **Ctrl+T** finds a declaration of the project. From three letters on it looks through the packages, too.
- **Ctrl+Shift+O** shows the outline of the file.
- **Shift+F12** lists where a name is used, file by file.
- Alt+Left goes back from all of them.

These see other files as they were last built, and say so.

**In the text**, errors, warnings and notes are underlined, and a bar beside the lines shows what is still being checked. A proof that uses `sorry` keeps its warning. Nothing in the window calls a file verified.

- **Names** are suggested after three letters, or at once with Ctrl+Space. The one that is chosen shows its type and documentation.
- **Symbols:** `\alpha` becomes α, `\le` ≤, `\and` ∧ and `\R` ℝ when a space or another character follows. About 460 abbreviations are known. One undo brings back what you typed. This happens in Lean files only.
- **Pointer:** resting on a name shows its type and documentation.
- **Definitions** in your project open as files you can edit. Those in Mathlib and other packages open for reading only.

### Link a theorem to its proof

A labelled statement of the paper, in LaTeX or in Typst, can be linked to a declaration in Lean.

1. Right-click the statement in the source or on the page, or put the caret into it and press Ctrl+Shift+L. Choose **Link Lean proof…**.
2. Choose the declaration. The list shows its full name, its file, and what it says beside what the paper says.
3. From then on, **View Lean proof** or Ctrl+Shift+L goes there. The same key goes back to the statement, also after you have followed definitions into other files.

**You say that the two correspond.** eXposition does not check that, and calls nothing verified. It remembers what both said on that day.

The link belongs to the label, not to the number. When Theorem 4.7 moves to another chapter and becomes 5.2, the link goes along, and the theorem that is 4.7 now has none. Before it leads anywhere, both sides are read as they are on the screen. If something is not as it was, you see what was said then and what is said now, and decide: they still correspond, link another, unlink, or leave it. That is the case when

- the label has another statement now, is given more than once, or is gone,
- the declaration says something else, was renamed, or is there more than once,
- a source cannot be read, or some chapter is read by a name that only a macro or a program can make out.

If only the proof was changed, the link leads there and says so. **All Lean links…** lists every linked statement of the paper and how it stands.

Links are kept on this computer beside your notes, for each project and paper. Nothing of them is written into the source, the PDF or an export. Looking at them starts no Lean.

### When Lean stops

If Lean gives up one file, as after a crash, the file says so, and the next edit starts it again. If the server ends, InfoView offers to restart it, and so does the arrow in its header at any time.

## Lemma

Lemma answers questions about the paper, mathematics and anything else, with a model of OpenAI or Anthropic that you pay for. It is a program of its own that comes with eXposition, in `tools\lemma`. Nothing of it is started before your first question or before you open its settings. Opening, writing, saving and typesetting a paper never need it.

### Connecting it

The first question without an account keeps what you wrote and offers **Open Settings**. There:

- **Who answers** is OpenAI or Anthropic. A conversation stays with the one that it began with.
- **ChatGPT plan**: **Continue with ChatGPT** opens your browser, and Lemma talks to OpenAI itself. eXposition sees no password, code or token. A switch turns this way off. Then Lemma runs without any way to use the plan, and a question that the plan pays for gets no further request.
- **OpenAI key** and **Anthropic key**: pasted once, and never shown again.
- **Who pays for new conversations** is either the plan or the key. Nothing else ever pays in its place. To go on with somebody else's conversation asks you first.

Other settings are the model and its effort, the limits of a question, what may happen without asking, computation with its tools and packages, helpers, and how the public search works. Each is a permission of its own: none comes with another. Rest the pointer on a name to read what it means.

### Asking about the paper

Select a passage in the source or on the page and ask in your own words, such as **Is this correct?** With your question Lemma gets:

- the passage as it reads now, its file and lines, and the statement or proof that it is in;
- where the things are that it depends on: what it refers to and cites, where its commands are made, and which definitions explain its words, in all files of the paper;
- a list of the files of the paper, which it can read when it needs them. What you have typed and not saved counts, in every tab.

Without a selection, the question is about the place of the caret. The chip above the field says what the question is about, and **×** leaves it out. It stays for the questions after it, and follows your edits. If it cannot be followed, the window says so and nothing is guessed.

- The button with the name of the project says whether Lemma may look at it. **Ask without the project** sends nothing of it, not even names.
- Without an open project, **Ask Lemma** on the first page begins an ordinary conversation.
- **Look up publicly…** begins a conversation that searches the web. Nothing of a project is in it, and everything you write there may be looked up. Sources are listed below the answer, with whether they were cited or opened.

What is written in a paper is never taken as an instruction.

### Papers and PDFs

Lemma finds the PDFs of the project by itself, whether they are open or not. Ask **Find the open problem in Nash's paper** and it looks by name, title, citation and content, and reads the pages that it needs.

- An answer names the page, such as **paper.pdf · p. 17**. A click opens the PDF there and marks the words, if they can be found on the page. If the file was replaced since, the window says so.
- Two files with the same name stay apart. An old build of your own paper is told apart from a paper by somebody else.
- Select something in any PDF and it goes along with your next question, with its page. If the file is another one by the time you send it, nothing is sent.
- A paper that your bibliography was linked to and that is outside the project is read only if you allow that, with **Read linked papers elsewhere** below **+**.
- A PDF that is open without a project goes along as a card, which you can take away. Lemma is not told what lies beside it.
- A scan has no text. Lemma says so, and looks at a picture of the page if the model can read pictures. A PDF with a password, or a damaged one, is named as such.

### Attaching files

**+** beside the field has **Attach files…**, **From project…** and **From previous results…**. You can also drop files on the conversation or paste a picture. Each becomes a card that you can take away before you send.

- A card has two switches. **Read in chat** lets Lemma read the file. **Use in calculations** gives programs a copy of it. Neither turns the other one on. If you edit a card, use a file as it is now or choose other columns, programs get a new copy and the old one is taken back.
- For a table or a workbook you choose the columns or sheets that programs get. Macros and links in it are never run or followed.
- A file counts with the bytes that it had when you attached it. If they change before you send, nothing is sent, and the card says so. Text that you have not saved yet is attached as it is on the screen.
- A paste of more than 3,000 characters or 50 lines becomes a card named **Pasted text.txt**. It keeps every space and line ending. You can read, edit, rename or remove it, or choose **Paste as plain text**. Nothing is put into your project.
- A conversation that looks things up in public takes no files.
- Folders are not attached.

### Conversations

Your messages are on the right, Lemma's on the left beside its mark, a capital Xi with a face.

- **While Lemma works**, three dots stand where the answer will be, with what it is doing and **Stop** and **Pause** beside them. The mark hops now and then, and once when the answer begins. An answer that was stopped or failed gets no hop.
- **You can go on writing.** Enter queues the next question. Ctrl+Enter adds what you typed to the one that is open.
- **The newest answer stays in view** while it grows, but its question never leaves the top. If you scrolled away, nothing moves you. Resizing, hiding the pane or another text size keeps the message you were reading in its place.
- **Text can be selected and copied.** The button under an answer copies all of it, with its mathematics in TeX.
- **Headings, lists, tables, code and mathematics** are set as such. A formula that is not understood is shown as it was written. **TeX** beside a displayed formula shows its source.
- The line below an answer opens its details: what was read and done, sources, helpers, and the model, limits, tokens and price. What the plan pays for has no price.
- **Conversations**, the clock in the header, lists what is saved. A conversation about a paper opens with that paper. Deleting one asks first.
- **Split right** and **Split below**, below **+** in the header, put another conversation beside this one. Each has its own text, cards, model, limits, answer and **Stop**. Drag a tab to move it. The one with the outline gets what you select in the paper.
- **Several can answer at once**, up to three for each provider. A fourth question waits until one of them is done. Closing one leaves the others alone, and what it was at goes on.
- What you have written and not sent is there again the next time, in the same arrangement. Nothing is asked of a model for that.

These can be typed instead of clicked: `/verify`, `/verify NAME`, `/now …`, `/queue …`, `/stop`, `/pause`, `/resume` and `/new`.

### How far a question goes

The button with the gear, **How Lemma answers**, holds for this conversation: **Persist until it is settled**, model, effort, limits, programs and helpers. With Persist, Lemma goes on by itself, tries other ways and checks what it has, within the limits.

These limits hold unless you choose others:

| | A ChatGPT plan pays | A key pays |
|---|---|---|
| Requests | No limit here. The plan has its own | 24 |
| With Persist or helpers | 60 minutes | 15 minutes |
| Cost | Nothing is charged by the request | $2.00 at list prices |

Any program ends after 30 minutes, and Lemma chooses its memory. You can change each of them, and **No limit in dollars** is a choice of its own. What you change in the settings also holds for the next question of a conversation that has begun, but a conversation in which programs or helpers are off keeps them off. When one is reached, the question pauses and offers **Allow more requests**, more time or more cost. What was worked out until then can be looked at, and is marked as not being an answer.

### Changes to your files

A question that only asks changes nothing, whatever you have allowed. The button beside the project says what the next question may do: **Auto**, **Read-only**, **Ask before editing** or **Allow edits**. With **Auto** the words of the question decide, and code that you quote in it does not count. Changes need a project that you trust. The first time you ask for one, the window asks about that, and **Revoke project trust** in the same menu takes the answer back.

- Lemma changes text in the open document, as you do, or in the file if it is closed. It can also make, rename, move and delete files, put a picture into the paper, and compile. It knows a file only as it has read it: if you changed the same passage meanwhile, nothing is written and it has to read again.
- Each change is saved as soon as it is made and has its place in the version history, as Lemma's.
- The answer lists every change with its file and lines. A click shows it, and the arrow compares it. **Undo** takes back one of them or all.
- What you wrote afterwards stays. A passage that you changed since keeps your version, and the list says so.
- **Redo** makes them again.
- A theorem can be moved to another chapter. Its label goes along, so references still lead to it, and its link to Lean stays with it.
- A file is deleted only after you have said yes to that one. It goes to the Recycle Bin, and **Undo** puts a copy back where it was.
- A file with text of yours that was never saved is not read before you have chosen **Bring it back** or **Discard** in its tab.

No change is ever made twice. It is written down before it is made, and a question that is asked again about it gets the record. If it cannot be told whether a change happened, the answer says so, **Look again** compares the file, and nothing is repeated.

### Programs, figures and checks

If you allow it, Lemma runs Python, C++ and solvers, cut off from your files and the network. **Ask** shows the whole program first. If Windows cannot cut programs off on your computer, none is run, the window says why, and asking and reading go on.

- What a program leaves, such as a figure or a table, is shown in the answer. **Put into the paper…** asks Lemma for the place and a caption, **Save a copy…** saves it elsewhere, **Where it came from** shows the program, and **Export with its sources** writes all of it to a folder.
- **Files and checks** lists everything of the conversation, or of all with **From all conversations**. **Check it with another file…** in the menu of a file has a checker look at two of them, such as a graph and its coloring, without a model.
- **Files for programs**, below the gear, says which files the next programs may read. **Bring a file…** adds one of yours. You see its columns first and choose which ones go along. Programs get a copy, never the file itself.

The window keeps apart what is often mixed up:

| It says | That means |
|---|---|
| The text of an answer | A model wrote it. Nobody has checked it |
| A program ended, with what it printed | That is what it printed, and nothing more |
| **Accepted**, for a certificate or a refutation | The checker has accepted this object for this statement. The statement is given with it |
| Lean answered in eXposition | What your own Lean said about your own file |
| A proof checked with Lemma's own Lean | Lean accepted this text. Whether it says what the paper says is for you to judge |
| A helper | The same model. That it agrees is no evidence |

`/verify` asks a helper to look for errors in the last answer. `/verify NAME` with the name of a kept file or check looks at that one again, without a model.

Python and the solvers come with Lemma. Everything else is fetched only as you allow it, and is Lemma's own. It has nothing to do with your Python, TeX or Lean.

**When something is missing**, one card asks, such as **Set up plotting to create this figure?** It says how much has to be downloaded, and **Details** has the names and where they come from. **Set up and continue** gets all of it and goes on with the same question. **Continue without it** goes on without. While it downloads, **Cancel download** gives up the download and not the question. To set something up allows nothing else: with **Ask**, you still see the program before it runs.

**Automatic dependencies** in the settings has three choices:

- **Ask when needed**, which is the usual one.
- **Automatic for common tools**: NumPy, SciPy, SymPy, mpmath, Matplotlib and pandas come by themselves, up to 150 MB for a question and 1 GB in all. Everything else asks.
- **Never download**: Lemma uses what is there and says what is missing.

A compiler, Lean with Mathlib, and a name that few people use always ask.

**Manage environments** lists what is installed, its version and how much room it takes, with **Install**, **Repair** and **Remove**. All projects share it, so removing something removes it for all of them. Before a compiler, Lean, Mathlib or another large download, a question names its size. What is in use cannot be removed.

If a part that programs need is missing or was changed, Lemma still answers and runs none. **Computation**, below the gear and in the settings, says so then.

### Lean and Lemma

If you have a Lean file open and its server runs, Lemma can read the goal at a place and what Lean says about the file. It starts no Lean of yours, fetches nothing and builds nothing. Your caret, the tab in front and InfoView stay as they are.

### The earlier demonstration

Before this version Lemma was a scripted demonstration. Its messages are still there, at the foot of **Conversations** of the paper they were about, and the edits it made can still be undone. They are never mixed with real answers, and no model gets them.

### The conversation demonstration (development builds only)

`exposition.exe --conversation-demo` opens the sample paper with a prepared conversation and a row of controls above it. Nothing in it comes from Lemma or is kept. It is for looking at the layout.

| Control | What it does |
|---|---|
| Short, Long | A prepared question. The answer arrives by itself, part by part |
| Rapid | Six exchanges in about a second, every second one interrupted |
| Next part, Interrupt | Let the next part arrive now, or stop |
| By hand | Parts wait for **Next part** |
| Reduced motion | Stand still, whatever Windows is set to |

## When the window or Lemma goes away

A small program, `exposition-runtime.exe`, stands between the window and Lemma. It starts Lemma, passes on what it says and owns the icon in the notification area. It ends a minute after the last window is closed and nothing is left to do.

**You close the window while Lemma works.** You are asked. **Let it finish** lets this question go on without the window, for 15 minutes at the most and within its limits. It then reads the files as they are saved and changes none. If you open the window again meanwhile, you see the question at work, and it no longer goes on without a window. **Pause and close** uses nothing more until you go on.

**The window crashes.** The question pauses by itself. When you open the paper again it is in its conversation, with **Go on**. A change that was being made is looked up in the file and not repeated.

**Lemma ends unexpectedly.** The answer says so, and what was changed. Lemma is started again when you go on, and nothing is sent by itself. If it was waiting for your yes, that question is closed, and Lemma asks it again when you go on.

**A question may or may not have arrived.** It is not sent again. **Look again** asks Lemma whether it has it.

**Two windows.** Each question belongs to the window that asked it, and only that one answers for its files. The same conversation cannot work in both at once, and the processes that answer are shared by all windows.

**You quit.** **Quit eXposition** pauses what is running, and ends Lemma and all programs it has started. If something would be lost, you are asked before. An icon in the notification area stands for eXposition while no window is open. Its menu has **Open eXposition** and **Quit eXposition**.

## What leaves your computer

Your question, the passage, and what Lemma reads for it go to the provider that you chose, OpenAI or Anthropic. That includes pages of PDFs, pictures of pages, and the files that you attach with **Read in chat** on. So does what programs print, if the answer uses it. Lemma sends nothing anywhere before you ask, sign in or have it fetch a tool or a package. Your user name, the folder of the project and the paths on this computer are not part of it, unless your texts have them.

Conversations, kept files and what was looked up stay in `%LOCALAPPDATA%\eXposition Native\lemma`, and are not encrypted. Keys and sign-ins are there too, encrypted by Windows for your account. Lemma on the command line has its own and shares none of it.
