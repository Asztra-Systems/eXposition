# Functionality

What the prototype does today. For limits and untested areas, see [capabilities.md](capabilities.md).

## The window

The files are on the left, the work area is in the middle, and the typeset paper is on the right at full height. In the work area the source sits above Lemma. When the source is hidden, Lemma fills the area. Every border between them can be dragged.

Hiding or resizing anything keeps the document, the conversation, the unsent message and the reading position.

| Key | Action |
|---|---|
| Ctrl+E | Show or hide the source |
| Ctrl+B | Show or hide the files |
| Ctrl+S | Save now |
| Ctrl+Z | Undo |
| Ctrl+Y, Ctrl+Shift+Z | Redo |
| Enter, Shift+Enter | Send the message, or start a new line in it |

## Files

- The explorer lists the open folder. LaTeX byproducts and hidden files are left out.
- `.tex` files can be opened. Other files are listed but cannot be opened.
- Opening a folder opens its `main.tex`, or the only file in it that contains `\documentclass`.

## Saving

- The text is saved 400 ms after you stop typing, and at least about every 2 seconds while you keep typing.
- Saves run in the background. If you type during a save, the newer text is saved next.
- A save replaces the file in one step, so another program never reads half a file. Line endings and a byte order mark are kept.
- If another program changes the file, autosave stops and asks. **Keep mine** writes your text. **Use theirs** loads the other version as an edit, which you can undo.
- Closing the window saves first. If that fails, the window stays open and says so. Closing it again discards the changes.

## The paper

- Every save starts a build with `pdflatex` in the background. Edits made during a build lead to one more build, of the newest text.
- Generated files go to a temporary folder, not beside your paper.
- If a build fails, the last good pages stay, marked as from an earlier revision, with the errors listed. Clicking an error goes to its line.
- A late result never replaces a newer one. Pages and their link to the source always change together.
- After a rebuild the page stays where you were reading.
- The page can be zoomed from 50% to 300%, or fitted to the width by clicking the percentage. Zooming keeps the line at the top and the middle of the view. A page wider than its pane scrolls sideways.

## Between the page and the source

- Drag across text on the page to select it. The selection joins your next message to Lemma, with its file, its source lines and the revision the page was built from. The **×** beside it leaves it out.
- Double-click a passage to show its source, highlighted for a moment. If you have edited since the build, the place is moved along with your edits.
- If a place on the page has no certain source, nothing in the source moves.

## Lemma (scripted demo)

Lemma recognises two prompts, and only about the flawed theorem of the sample paper:

- **Is this true?** gives a counterexample. It changes nothing.
- **Add the missing hypothesis and correct the proof.** edits the statement and the proof.

Any other prompt or passage gets a reply that says what the demo covers.

Edits are proposed against the revision you asked about. Before anything is written, both targets are found in the current text:

- If you typed elsewhere, the targets are followed to their new place.
- If you changed either target, neither edit is applied and Lemma says why.

The two edits are separate undo steps. The response lists each one with its lines, its state and a comparison.

**Undo changes** reverses what is left of a response in one step:

- A change you already undid is skipped.
- A passage you edited afterwards keeps your version.
- When nothing is left, it writes nothing, and redo still works.

**Hold edits** keeps prepared edits waiting until you release them, so the demo can be rehearsed. It exists in development builds only.
