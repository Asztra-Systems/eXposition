# Functionality

What the prototype does today. For limits and untested areas, see [capabilities.md](capabilities.md).

## The window

The files are on the left, the work area is in the middle, and the typeset paper is on the right at full height. In the work area the source sits above Lemma. When the source is hidden, Lemma fills the area. Every border between them can be dragged.

The paper and every open Lean file have a tab above the source. With a Lean file in front, InfoView takes the space below it and Lemma folds to its header, from which it can be opened again. Back in the paper's source, that space returns to Lemma. The typeset pages do not move in either case.

A Lean file opened without a paper gets the whole window, with InfoView on the right. Lemma is not shown then, because a conversation belongs to a paper.

Hiding, switching or resizing anything keeps the document, the conversation, the unsent message, the caret and the reading position.

| Key | Action |
|---|---|
| Ctrl+E | Show or hide the source |
| Ctrl+B | Show or hide the files |
| Ctrl+I | Show or hide InfoView |
| Ctrl+J | Unfold or fold Lemma below a Lean file |
| Ctrl+S | Save now |
| Ctrl+Q | Quit eXposition and Lemma |
| Ctrl+Z | Undo |
| Ctrl+Y, Ctrl+Shift+Z | Redo |
| Enter, Shift+Enter | Send the message, or start a new line in it |
| Ctrl+Space | Suggest names (Lean) |
| Enter, Tab, Escape | Take the suggestion, or close the list (Lean) |
| F12, Ctrl+click | Go to the definition (Lean) |
| Alt+Left | Go back to where you came from (Lean) |

One undo takes back what was typed in one place without a pause of a second. An edit of Lemma's that arrives while you type is a step of its own, between what you typed before it and after it.

## Files

- The explorer lists the open folder. LaTeX byproducts and hidden files are left out.
- `.tex` and `.lean` files can be opened. Other files are listed but cannot be opened.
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
- The page can be zoomed from 50% to 300%, or fitted to the width by clicking the percentage. Zooming keeps the line at the top and the middle of the view. A page wider than its pane scrolls sideways.

## Between the page and the source

- Drag across text on the page to select it. The selection joins your next message to Lemma, with its file, its source lines and the revision the page was built from. The **×** beside it leaves it out.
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

## When the window or Lemma goes away

Each request is written down before it is sent, and Lemma writes down that it accepted a request before it confirms it or acts on it. A request that arrives twice is carried out once.

**The window closes or crashes.** Lemma goes on. It makes the edits in the saved file, after finding both passages in it again, and compiles the paper. When you open the paper again, the conversation is there with its one response. **Undo changes** works on it and keeps what you wrote since. Ctrl+Z does not reach back to before the window closed.

**The window is open but does not answer.** Lemma leaves the file alone and waits, because the window may hold text that is not saved.

**Lemma ends unexpectedly.** The response says how far it got and whether anything was changed. You can go on writing. **Reconnect** starts Lemma again and sends nothing. **Try again** sends the request as a new one.

**A write was interrupted.** The file itself is compared with the text before and after the edit. If it holds the edit, that is recorded and not repeated. If it cannot be told whose text it is, the file stays as it is, the response says so, and no undo is offered.

**You quit.** **Quit eXposition** stops the running request, its LaTeX run and both programs. The next time, the response says that you quit and what had been changed.

While Lemma runs without a window, an icon in the notification area shows what it is doing. Its menu has **Open eXposition** and **Quit eXposition**.
