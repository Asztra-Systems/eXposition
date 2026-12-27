# Functionality

What the prototype does today. For limits and untested areas, see [capabilities.md](capabilities.md).

## The window

The files are on the left, the work area is in the middle, and the typeset paper is on the right at full height. The work area has a tab for the paper's source, for every open Lean file and for every PDF opened for reading. Lemma can be shown below the tabs, or in their place.

Each of these can be put away and brought back with a key, with a button at the top right, or in the **View** menu. Something always stays: either the tabs or Lemma. Hiding, switching or resizing anything keeps the document, its undo history, the conversation, the unsent message, the caret and the reading position. It starts no build, no Lean and no request.

| Key | Action |
|---|---|
| Ctrl+B | Show or hide the files |
| Ctrl+M | Show or hide the typeset paper |
| Ctrl+J | Show Lemma below the tabs, or hide Lemma |
| Ctrl+E | Give Lemma the place of the tabs, or go back |
| Ctrl+I | Show or hide InfoView |
| Ctrl+, | Open or close Settings |
| F6, Shift+F6 | Go to the next or the previous part of the window |
| Up, Down, Enter | Choose and open a file, while the list of files has the keyboard |
| Escape | Close the menu or Settings |
| Ctrl+S | Save now |
| Ctrl+O | Open a PDF to read |
| Ctrl+Q | Quit eXposition and Lemma |
| Ctrl+Z | Undo |
| Ctrl+Y, Ctrl+Shift+Z | Redo |
| Enter, Shift+Enter | Send the message, or start a new line in it |
| Ctrl+Space | Suggest names (Lean) |
| Enter, Tab, Escape | Take the suggestion, or close the list (Lean) |
| F12, Ctrl+click | Go to the definition (Lean) |
| Alt+Left | Go back to where you came from (Lean) |

**Where something is hidden, it says so.** If a build fails while the typeset paper is hidden, the status bar shows it, and a click there brings the pages and the errors. While Lemma works out of sight, the status bar shows **Lemma is working**. A file that cannot be saved shows that above its text and at the bottom left.

**Following something from behind Lemma.** When Lemma has the whole work area, a double-click on the page, an error or another file shows the tabs for the moment. The arrangement that is remembered stays as it was.

**Borders** can be dragged, or moved with the arrow keys once the Tab key has reached them. In a small window the list of files gives way first. The widths you chose come back when there is room again.

**InfoView** is below the source when the typeset paper is shown beside it, and to the right when a Lean file was opened alone. The button in its header moves it. Without room beside the source it is below.

**A PDF or a Lean file without a paper** gets the window for itself, without a place for a typeset paper or for Lemma. For a PDF the list of files stays closed, and only that file is read.

### What is remembered

- **For each paper:** which parts are shown, how large they are, and where InfoView is. Two papers with the same file name are kept apart. A new paper starts with the usual arrangement. Lean files without a paper share one.
- **For the application:** the theme, the text size, and the window's place, size and whether it was maximized. It never opens minimized, in full screen or where no monitor can show it.
- **Not remembered:** open tabs, PDFs and Lean files. What you name when you start the application decides what is open.

**View**, then **Reset Layout**, gives the paper in front the usual arrangement and leaves everything else alone. **Restore appearance defaults** in Settings is for the theme and the text size.

All this is in `preferences.json` in your data folder. If a part of it cannot be read, that part starts anew. If it cannot be written, everything else goes on.

### Settings

- **Theme:** dark or light. The typeset pages and other PDFs keep their own colours.
- **Text size:** 10 to 24, for LaTeX, Lean and the conversation with Lemma. Zoom of the pages is separate.

A change shows at once and is kept without a button. The caret, the selection and the undo history stay.

### Keys and buttons

A button that acts on the text leaves the caret and the selection there. After Settings or the menu is closed, typing goes on where it was. While something fills the whole screen, only its own keys, Ctrl+S and Ctrl+Q work.

One undo takes back what was typed in one place without a pause of a second. An edit of Lemma's that arrives while you type is a step of its own, between what you typed before it and after it.

## Files

- The explorer lists the open folder. LaTeX byproducts and hidden files are left out.
- `.tex` and `.lean` files can be edited, and PDFs can be read. Other files are listed but cannot be opened.
- Opening a folder opens its `main.tex`, or the only file in it that contains `\documentclass`.

## Saving

- The text is saved 400 ms after you stop typing, and at least about every 2 seconds while you keep typing.
- Saves run in the background. If you type during a save, the newer text is saved next.
- A save replaces the file in one step, so another program never reads half a file. Line endings and a byte order mark are kept.
- If another program changes the file, autosave stops and asks. **Keep mine** writes your text. **Use theirs** loads the other version as an edit, which you can undo.
- Closing the window saves first. If that fails, the window stays open and says so. Closing it again discards the changes.
- A paper or Lean file can be open in one window at a time.
- All of this holds for Lean files as well.

## The paper

- Every save starts a build with `pdflatex` in the background. Edits made during a build lead to one more build, of the newest text.
- Generated files go to `%LOCALAPPDATA%\eXposition Native`, or to the folder that `EXPOSITION_STATE` names, not beside your paper.
- The same text is compiled once, whether the window or Lemma asks for it. Opening a paper again uses the last result. **Rebuild** and the arrow above the pages always compile.
- If a build fails, the last good pages stay, marked as from an earlier revision, with the errors listed. Clicking an error goes to its line. The pages are also there when you open a paper that does not compile, but they lead to no source until it does.
- A late result never replaces a newer one. Pages and their link to the source always change together.
- After a rebuild the page stays where you were reading.
- The pages are read like any other PDF. See the next section.

## Reading

The typeset paper and every other PDF are read in the same way. Each has its own place, zoom, layout, search and way back, and none of them moves another.

A PDF that is not your paper is only read. Nothing is written to it or beside it. It opens in a tab next to the source, so the typeset paper stays in view. Choosing a file again that has changed since reads it again and keeps the page.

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
| F11 | Full screen |
| Ctrl+C | Copy the selected text |
| Escape | Put away what is in front: a menu, the search, full screen, the selection |

These keys belong to the pages that were clicked last. After a click elsewhere, Ctrl+F, F3 and F11 still reach the paper in front. While you type in the source or to Lemma, all keys belong to the text.

- **Links** inside the document are followed with a click, also on either page of a spread. The line they lead to lights up briefly. Dragging across a link selects its text. Links that lead out of the document, to websites, files or programs, do nothing.
- **Back** returns to the exact place, zoom and layout from which you left. Links, bookmarks, page numbers, searches and long ways with Home and End can be taken back. Scrolling and zooming are not steps of their own. All matches of one search count as one step.
- **Find** ignores capitals and accents, and finds words divided at the end of a line, ligatures, and formulas whatever their spacing. It starts from the page you are reading and goes round at the end. Pages without text are counted, and a scanned paper says that there is no text to search.
- **Contents** shows the bookmarks of the document, with the one you are at marked. A document without bookmarks has no such button.
- **Layouts:** continuous, single page, two pages, and two pages with the first one alone, as in a book. Zoom goes from 25% to 500%.
- **Full screen** shows one paper on the whole monitor. Its controls appear at the top when the pointer goes there. Leaving it brings the panes back as they were, on the page you reached.
- **Dragging** the margin or with the middle button moves the page. In a narrow pane, the buttons for contents and full screen go into the menu under the percentage.
- **Your place** in each PDF is kept in your own data folder: page, zoom and layout. A PDF whose content has changed opens at its beginning, with the same zoom and layout.
- A file that is damaged or protected by a password says so and can be tried again.

In your own paper, the way back survives a rebuild: each place is carried to the new pages, and one whose text is gone is left out.

## Between the page and the source

- Drag across text on the page to select it. The selection joins your next message to Lemma, with its file, its source lines and the revision the page was built from. The **×** beside it leaves it out.
- Only passages of your own paper go to Lemma. A selection in another PDF stays there, and does not replace the one Lemma has.
- Double-click a passage to show its source, highlighted for a moment. If you have edited since the build, the place is moved along with your edits.
- If a place on the page has no certain source, nothing in the source moves.

## Lean

Lean runs as `lake serve` in the Lake project that contains the file. It starts with the first Lean file you open, or with the first question to Lemma about one. Opening a paper or looking through the files starts nothing. One server serves all files of a project, and it reads what is in the editor, saved or not. It ends with the window, or once no file has needed it for a minute. The next file or question starts it again.

Before it starts, the project is checked: the Lean version it names is installed, its packages are there at the revisions its manifest names, and Mathlib has its compiled files. If something is missing, InfoView says what it is and which command provides it. eXposition does not run that command. A package whose revision cannot be read from its Git folder counts as missing, because Lake might fetch it. The file can be edited all the same. **Try again** checks once more and sends Lean the text as it is by then.

**InfoView** follows the caret:

- Inside a proof by tactics, it shows the hypotheses and every open goal.
- At a term, it adds the type that Lean expects there.
- Below them are Lean's messages about the whole file, with those at the caret highlighted. Clicking the line number of one goes to its place.
- It tells apart that Lean is starting, that it is still checking, that there is no goal at this position, that no goals remain, and that Lean is unavailable. An answer that belongs to an older text or another place is dropped.
- Its text can be selected and copied, and the button at the top copies the goals.
- It can be closed, or moved beside the source. It stays that way until you change it or close the window.

**In the text**, errors, warnings and notes are underlined, and a bar beside the lines shows what is still being checked. A proof that uses `sorry` keeps its warning. Nothing in the window calls a file verified.

- **Suggestions** come from Lean after three letters, or at once with Ctrl+Space.
- **Symbols:** `\alpha` becomes α, `\le` ≤, `\and` ∧ and `\R` ℝ when a space or another character follows. About 460 abbreviations are known. One undo brings back what you typed. This happens in Lean files only.
- **Pointer:** resting on a name shows its type and documentation.
- **Definitions** in your project open as files you can edit. Those in Mathlib and other packages open for reading only.

If Lean gives up one file, as after a crash, the file says so, and the next edit starts it again. If the server ends, InfoView offers to restart it, and so does the arrow in its header at any time.

## Lemma (scripted demo)

Lemma is a program of its own, `lemma.exe`. The first message starts it. Opening, writing, saving and typesetting a paper never need it.

### The conversation

Your messages are on the right, Lemma's on the left beside its mark, a capital Xi with a face. A passage you asked about is quoted in your message.

- **While Lemma works on an answer**, three dots stand where the answer will be, with what it is doing and **Stop** beside them. The mark hops now and then. When the answer begins, it takes the place of the dots and the mark hops once. An answer that was stopped or failed gets no hop, and older answers stand still.
- **A click on a mark** makes that one hop. It does nothing else: the unsent message, the caret and the selection stay.
- **The newest answer stays in view** while it grows, but its question never leaves the top. If you scrolled away, nothing moves you. Resizing, hiding the pane or another text size keeps the message you were reading in its place.
- **Text can be selected and copied**, with its mathematics as `e^{2πi/n}` or `x_n`. The button under an answer copies all of it. It shows for the newest answer, and for others while the pointer is there.
- **If Windows is set to show no animations**, the mark and the dots stand still.

### What it answers

Lemma recognises two prompts about the flawed theorem of the sample paper, and only about that:

- **Is this true?** gives a counterexample. It changes nothing.
- **Add the missing hypothesis and correct the proof.** edits the statement and the proof.

It also recognises **What is the goal in NAME?** for a theorem or definition of the Lake project around the paper, by its name. It shows the goal before the last step of the proof, with the file, the line and that step:

- The words around it are scripted. The goal is Lean's, from the same server that InfoView uses.
- The theorem may be in a file that is not open. It is looked up in the current text, so unsaved edits count. Such a file stays with the server until Lemma is asked about another one, or for about a minute after the answer.
- Nothing else moves: not your caret, not the tab in front, not InfoView, and no file is changed.
- If the text changes before the answer is there, Lean is asked again. If the theorem is gone by then, or several have that name, Lemma says so and shows no goal.
- If the window closes first, the response says that the inspection was interrupted.

Any other prompt or passage gets a reply that says what the demo covers.

Edits are proposed against the revision you asked about. Before anything is written, both targets are found in the current text:

- If you typed elsewhere, the targets are followed to their new place.
- If you changed either target, neither edit is applied and Lemma says why.

The two edits are separate undo steps. The response lists each one with its lines, its state and a comparison.

**Undo changes** reverses what is left of a response in one step:

- A change you already undid is skipped.
- A passage you edited afterwards keeps your version.
- When nothing is left, it writes nothing, and redo still works.

While Lemma works, the response shows the step it is at and a **Stop** button. One request runs at a time. **Stop** ends it before its next step. If the edits were already saved, the response says so and offers to undo them.

**Hold edits** keeps prepared edits waiting until you release them, so the demo can be rehearsed. It exists in development builds only.

### The conversation demonstration (development builds only)

`exposition.exe --conversation-demo` opens the sample paper with a prepared conversation and a row of controls above it. It shows how longer mathematical answers will look. Nothing in it comes from Lemma, is computed by a model, or is kept: it is gone when the window closes. What you type yourself still goes to the scripted Lemma, and no prompt of yours ever starts a prepared answer.

| Control | What it does |
|---|---|
| Short, Long | A prepared question. The answer arrives by itself, part by part |
| Rapid | Six exchanges in about a second, every second one interrupted |
| Next part, Interrupt | Let the next part arrive now, or stop |
| By hand | Parts wait for **Next part** |
| Reduced motion | Stand still, whatever Windows is set to |

The long answer has parts that no real answer has yet:

- **An equation** that was typeset beforehand. **TeX** shows its source and **∑** the equation.
- **Python** with colours, to fold and to copy. "Example output" was written down with it; nothing is run.
- **A figure** of the seven roots of unity and their sum. **Terms** or the arrow keys choose how many are added, **Replay** adds them one by one, and the button beside it gives the figure the room of the conversation. Escape goes back, to the same place and the same number of terms.

## When the window or Lemma goes away

Each request is written down before it is sent, and Lemma writes down that it accepted a request before it confirms it or acts on it. A request that arrives twice is carried out once.

**The window closes or crashes.** Lemma goes on. It makes the edits in the saved file, after finding both passages in it again, and compiles the paper. When you open the paper again, the conversation is there with its one response. **Undo changes** works on it and keeps what you wrote since. Ctrl+Z does not reach back to before the window closed.

**The window is open but does not answer.** Lemma leaves the file alone and waits, because the window may hold text that is not saved.

**Lemma ends unexpectedly.** The response says how far it got and whether anything was changed. You can go on writing. **Reconnect** starts Lemma again and sends nothing. **Try again** sends the request as a new one.

**A write was interrupted.** The file itself is compared with the text before and after the edit. If it holds the edit, that is recorded and not repeated. If it cannot be told whose text it is, the file stays as it is, the response says so, and no undo is offered.

**You quit.** **Quit eXposition** stops the running request, its LaTeX run and both programs. The next time, the response says that you quit and what had been changed.

While Lemma runs without a window, an icon in the notification area shows what it is doing. Its menu has **Open eXposition** and **Quit eXposition**.
