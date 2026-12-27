//! How the source is set: its font, and the colours of LaTeX.

use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use exposition_workspace::tex::syntax::{Token, tokens, verbatim};
use floem::prelude::*;
use floem::text::{Attrs, AttrsList, FamilyOwned, FontStyle};
use floem::views::editor::EditorStyle;
use floem::views::editor::core::buffer::rope_text::RopeText;
use floem::views::editor::id::EditorId;
use floem::views::editor::text::{Document, Styling};

use crate::theme;

pub struct LatexStyle {
    document: Rc<dyn Document>,
    family: Vec<FamilyOwned>,
    /// Plain text has the same font and no colours.
    is_tex: bool,
    /// Where the text is printed as it is, and the state of the document that
    /// was looked at.
    printed: RefCell<(Option<u64>, Vec<Range<usize>>)>,
}

impl LatexStyle {
    pub fn new(document: Rc<dyn Document>, is_tex: bool) -> Self {
        Self { document, family: theme::families(theme::MONO), is_tex, printed: RefCell::default() }
    }

    /// The part of a line that is inside a verbatim environment.
    fn printed(&self, line: Range<usize>) -> Range<usize> {
        let state = self.document.cache_rev().get_untracked();
        let mut printed = self.printed.borrow_mut();
        if printed.0 != Some(state) {
            *printed = (Some(state), verbatim(&String::from(&self.document.text())));
        }
        let found = printed.1.iter().find(|range| range.start < line.end && line.start < range.end);
        found.map_or(0..0, |range| range.start.saturating_sub(line.start)..range.end.min(line.end) - line.start)
    }
}

impl Styling for LatexStyle {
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

    fn apply_attr_styles(&self, _: EditorId, _: &EditorStyle, line: usize, default: Attrs, attrs: &mut AttrsList) {
        attrs.clear_spans();
        let text = self.document.rope_text();
        if !self.is_tex || line > text.last_line() {
            return;
        }
        let start = text.offset_of_line(line);
        let content = text.line_content(line);
        let printed = self.printed(start..start + content.len());
        for (range, kind) in tokens(&content, &printed) {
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
