//! How the source is set: its font, and the colours of LaTeX and Typst.

use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use exposition_workspace::project::Kind;
use exposition_workspace::tex::syntax::{Token, tokens, verbatim};
use exposition_workspace::typst::syntax::Parsed;
use floem::prelude::*;
use floem::text::{Attrs, AttrsList, FamilyOwned, FontStyle};
use floem::views::editor::EditorStyle;
use floem::views::editor::core::buffer::rope_text::RopeText;
use floem::views::editor::id::EditorId;
use floem::views::editor::layout::TextLayoutLine;
use floem::views::editor::text::{Document, Styling};

use crate::theme;
use crate::wrapping::break_wide_words;

pub struct SourceStyle {
    document: Rc<dyn Document>,
    family: Vec<FamilyOwned>,
    /// Plain text has the same font and no colours.
    kind: Kind,
    /// What was found out about the text, and the state of the document that was
    /// looked at.
    known: RefCell<(Option<u64>, Known)>,
}

enum Known {
    Nothing,
    /// Where LaTeX prints the text as it is.
    Printed(Vec<Range<usize>>),
    Typst(Parsed),
}

impl SourceStyle {
    pub fn new(document: Rc<dyn Document>, kind: Kind) -> Self {
        Self { document, family: theme::families(theme::MONO), kind, known: RefCell::new((None, Known::Nothing)) }
    }

    /// The coloured parts of the line at `line`.
    fn tokens(&self, line: Range<usize>, content: &str) -> Vec<(Range<usize>, Token)> {
        let state = self.document.cache_rev().get_untracked();
        let mut known = self.known.borrow_mut();
        if known.0 != Some(state) {
            let text = || String::from(&self.document.text());
            known.0 = Some(state);
            match &mut known.1 {
                Known::Typst(parsed) => parsed.update(&text()),
                other if self.kind == Kind::Typst => *other = Known::Typst(Parsed::of(&text())),
                other => *other = Known::Printed(verbatim(&text())),
            }
        }
        match &known.1 {
            Known::Typst(parsed) => parsed.tokens(line),
            Known::Printed(printed) => {
                let found = printed.iter().find(|range| range.start < line.end && line.start < range.end);
                let within =
                    |range: &Range<usize>| range.start.saturating_sub(line.start)..range.end.min(line.end) - line.start;
                tokens(content, &found.map_or(0..0, within)).into_iter().collect()
            }
            Known::Nothing => Vec::new(),
        }
    }
}

impl Styling for SourceStyle {
    fn id(&self) -> u64 {
        0
    }

    fn font_size(&self, _: EditorId, _: usize) -> usize {
        theme::code_size()
    }

    fn line_height(&self, _: EditorId, _: usize) -> f32 {
        theme::code_row()
    }

    fn font_family(&self, _: EditorId, _: usize) -> Cow<'_, [FamilyOwned]> {
        Cow::Borrowed(&self.family)
    }

    fn tab_width(&self, _: EditorId, _: usize) -> usize {
        2
    }

    fn apply_layout_styles(&self, id: EditorId, look: &EditorStyle, line: usize, made: &mut TextLayoutLine) {
        break_wide_words(self, id, look, line, made);
    }

    fn apply_attr_styles(&self, _: EditorId, _: &EditorStyle, line: usize, default: Attrs, attrs: &mut AttrsList) {
        attrs.clear_spans();
        let text = self.document.rope_text();
        if !self.kind.is_manuscript() || line > text.last_line() {
            return;
        }
        let start = text.offset_of_line(line);
        let content = text.line_content(line);
        for (range, kind) in self.tokens(start..start + content.len(), &content) {
            let span = default.clone();
            attrs.add_span(
                range,
                match kind {
                    Token::Command | Token::Escape => span.color(theme::info().text),
                    Token::Name => span.color(theme::accent_text()),
                    Token::Key => span.color(theme::success().text),
                    Token::Math => span.color(theme::warning().text),
                    Token::Mark => span.color(theme::subtle()),
                    Token::Verbatim => span.color(theme::muted()),
                    Token::Comment => span.color(theme::subtle()).font_style(FontStyle::Italic),
                },
            );
        }
    }
}
