//! What Lean says about a name under the pointer: its type, its documentation
//! and where it comes from.

use exposition_workspace::lean::session::Message;
use floem::AnyView;
use floem::prelude::*;
use floem::text::{Attrs, AttrsList};

use crate::infoview::{severity_icon, severity_tone};
use crate::theme;
use crate::widgets::icon;

pub const WIDTH: f64 = 540.0;
pub const HEIGHT: f64 = 320.0;

/// The parts of the little Markdown that Lean uses.
#[derive(Debug, PartialEq, Eq)]
enum Block {
    Code(String),
    Prose(String),
    /// Where the name is imported from.
    Origin(String),
    Rule,
}

fn blocks(markdown: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut prose = String::new();
    let mut code = None::<String>;
    let end = |prose: &mut String, blocks: &mut Vec<Block>| {
        let text = std::mem::take(prose);
        let text = text.trim();
        let origin = text.strip_prefix('*').and_then(|text| text.strip_suffix('*')).filter(|t| !t.contains('*'));
        match origin {
            Some(origin) => blocks.push(Block::Origin(origin.to_owned())),
            None if text.is_empty() => {}
            None => blocks.push(Block::Prose(text.to_owned())),
        }
    };
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            match code.take() {
                Some(text) => blocks.push(Block::Code(text.trim_end().to_owned())),
                None => {
                    end(&mut prose, &mut blocks);
                    code = Some(String::new());
                }
            }
        } else if let Some(code) = &mut code {
            code.push_str(line);
            code.push('\n');
        } else if matches!(line.trim(), "***" | "---") {
            end(&mut prose, &mut blocks);
            blocks.push(Block::Rule);
        } else if line.trim().is_empty() {
            end(&mut prose, &mut blocks);
        } else {
            prose.push_str(line.trim_end());
            prose.push(if line.trim_start().starts_with(['-', '*', '#']) { '\n' } else { ' ' });
        }
    }
    blocks.extend(code.map(|text| Block::Code(text.trim_end().to_owned())));
    end(&mut prose, &mut blocks);
    blocks
}

pub fn view(markdown: &str) -> Vec<AnyView> {
    let block = |block: Block| match block {
        Block::Code(code) => Label::new(code)
            .style(|s| {
                s.width_full()
                    .min_width(0.0)
                    .text_wrap()
                    .selectable(true)
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.5)
                    .line_height(1.5)
                    .color(theme::text())
            })
            .into_any(),
        Block::Prose(text) => prose(&text).into_any(),
        Block::Origin(text) => Label::new(text)
            .style(|s| {
                s.width_full()
                    .min_width(0.0)
                    .text_wrap()
                    .font_family(theme::SANS.to_owned())
                    .font_size(12.0)
                    .color(theme::subtle())
            })
            .into_any(),
        Block::Rule => rule(),
    };
    blocks(markdown).into_iter().map(block).collect()
}

pub fn rule() -> AnyView {
    Empty::new().style(|s| s.width_full().height(1.0).flex_shrink(0.0).background(theme::border())).into_any()
}

/// A message about the text under the pointer.
pub fn message(message: &Message) -> AnyView {
    let color = severity_tone(message.severity).text;
    Stack::horizontal()
        .children((
            Stack::new()
                .children(icon(severity_icon(message.severity), 14.0, move || color))
                .style(|s| s.padding_top(2.0).flex_shrink(0.0)),
            Label::new(message.text.clone()).style(|s| {
                s.flex_grow(1.0)
                    .flex_basis(0.0)
                    .min_width(0.0)
                    .text_wrap()
                    .selectable(true)
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.0)
                    .line_height(1.5)
                    .color(theme::text())
            }),
        ))
        .style(|s| s.width_full().gap(8.0).items_start())
        .into_any()
}

/// Running text with code between backquotes.
fn prose(marked: &str) -> impl IntoView + use<> {
    let (sans, mono) = (theme::families(theme::SANS), theme::families(theme::MONO));
    let plain = Attrs::new().family(&sans).font_size(13.0).color(theme::muted()).line_height(1.5.into());
    let mut attrs = AttrsList::new(plain.clone());
    let mut text = String::new();
    for (index, part) in marked.split('`').enumerate() {
        let start = text.len();
        if index % 2 == 0 {
            text.push_str(&part.replace("**", ""));
        } else {
            text.push_str(part);
            attrs.add_span(start..text.len(), plain.clone().family(&mono).font_size(12.0).color(theme::text()));
        }
    }
    RichText::new(move || (text.clone(), attrs.clone())).style(|s| s.width_full().min_width(0.0).text_wrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_lean_says_about_a_name_is_split_into_its_parts() {
        let said = "```lean\nadd_comm (a b : G) :\n    a + b = b + a\n```\n***\nAddition commutes,\nas `+` should.\n\nMore.\n***\n*import Mathlib.Algebra*";
        assert_eq!(
            blocks(said),
            [
                Block::Code("add_comm (a b : G) :\n    a + b = b + a".into()),
                Block::Rule,
                Block::Prose("Addition commutes, as `+` should.".into()),
                Block::Prose("More.".into()),
                Block::Rule,
                Block::Origin("import Mathlib.Algebra".into())
            ]
        );
        assert_eq!(blocks("```lean\nx : ℕ"), [Block::Code("x : ℕ".into())]);
        assert_eq!(blocks(""), []);
    }
}
