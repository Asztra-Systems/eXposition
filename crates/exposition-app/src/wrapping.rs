//! Lines that are wrapped in the editors.

use floem::text::{Attrs, AttrsList, LineHeightValue};
use floem::views::editor::EditorStyle;
use floem::views::editor::id::EditorId;
use floem::views::editor::layout::TextLayoutLine;
use floem::views::editor::text::Styling;

/// Break a word that is wider than its pane, such as an address, where the row is full. Floem says that it wants this
/// only after it has made the line, when it is too late, so the line is made once more. All others stay as they are.
pub fn break_wide_words(style: &dyn Styling, id: EditorId, look: &EditorStyle, line: usize, made: &mut TextLayoutLine) {
    let rows = made.text.parley_layout();
    if rows.width() <= rows.layout_max_advance() + 0.5 {
        return;
    }
    let family = style.font_family(id, line);
    let plain = Attrs::new()
        .color(look.ed_text_color())
        .family(&family)
        .font_size(style.font_size(id, line) as f32)
        .line_height(LineHeightValue::Pt(style.line_height(id, line)));
    let mut colors = AttrsList::new(plain.clone());
    style.apply_attr_styles(id, look, line, plain.clone(), &mut colors);
    made.phantom_text.apply_attr_styles(plain.color(look.phantom_color()), &mut colors);
    let text = made.text.text().to_owned();
    made.text.set_text(&text, colors, None);
}
