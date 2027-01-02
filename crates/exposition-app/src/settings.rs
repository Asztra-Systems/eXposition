//! Settings: how the window looks, whether papers may be looked up, and Lemma. They lie over the tabs, so that what is
//! being read stays beside them.

use std::cell::Cell;
use std::rc::Rc;

use floem::ViewId;
use floem::prelude::*;

use crate::connect;
use crate::restoring::checkbox;
use crate::shell::Shell;
use crate::theme::{self, Appearance, CODE_SIZE, CODE_SIZES, StyleExt};
use crate::widgets::{Emphasis, button, icon, icon_button, maybe, press_button, quiet_scroll, spacer, text};

const COLUMN: f64 = 560.0;

/// The view, and the control in it that gets the keyboard first.
pub fn view(shell: &Rc<Shell>) -> (impl IntoView + use<>, ViewId) {
    let shown = shell.panes.settings;
    let dark = choice("Dark", Appearance::Dark);
    let light = choice("Light", Appearance::Light);
    let first = dark.id();
    let choices = Stack::horizontal().children((dark, light)).style(|s| s.gap(12.0));

    let is_usual = move || theme::appearance() == Appearance::default() && theme::code_size() == CODE_SIZE;
    let size = Stack::horizontal()
        .children((
            icon_button(icon::MINUS, "Smaller text", || theme::set_code_size(theme::code_size() - 1)),
            text(|| theme::code_size().to_string())
                .style(|s| s.width(28.0).justify_center().font_size(13.0).semibold().flex_shrink(0.0)),
            icon_button(icon::PLUS, "Larger text", || theme::set_code_size(theme::code_size() + 1)),
        ))
        .style(|s| s.items_center().padding(2.0).border_radius(9.0).ring(theme::border()).flex_shrink(0.0));
    let sample = text(|| "\\begin{theorem}  % ∀ x ∈ ℝ, 0 ≤ x²".into()).style(|s| {
        s.width_full()
            .min_width(0.0)
            .text_ellipsis()
            .font_family(theme::MONO.to_owned())
            .font_size(theme::code_size() as f32)
            .height(f64::from(theme::code_row()) + 20.0)
            .items_center()
            .padding_horiz(14.0)
            .border_radius(9.0)
            .background(theme::sunken())
            .ring(theme::border_subtle())
    });
    let restore = button(
        None,
        || "Restore appearance defaults".into(),
        Emphasis::Plain,
        move || !is_usual(),
        || {
            theme::set_appearance(Appearance::default());
            theme::set_code_size(CODE_SIZE);
        },
    );
    let (lookups, _) = checkbox(
        shell.lookups,
        "Look up papers by DOI or arXiv number",
        "Only when you ask for one. The number goes to Crossref, DataCite or arXiv, and nothing else does.",
    );
    let lemma = connect::view(shell).into_any();
    let (place, to_lemma) = (lemma.id(), shell.panes.to_lemma_settings);
    let content = Stack::vertical()
        .children((
            Label::new("Appearance").style(|s| s.semibold().font_size(17.0)),
            section("Theme", "Pages keep their own colours.", choices),
            Stack::vertical()
                .children((
                    Stack::horizontal()
                        .children((
                            heading(
                                "Text size",
                                format!(
                                    "For LaTeX, Typst, Lean and the conversation, {} to {}. Usually {CODE_SIZE}.",
                                    CODE_SIZES.0, CODE_SIZES.1
                                ),
                            )
                            .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0)),
                            size,
                        ))
                        .style(|s| s.width_full().gap(16.0).items_center()),
                    sample,
                ))
                .style(|s| s.width_full().gap(12.0)),
            Stack::horizontal().children((restore, spacer())).style(|s| s.width_full()),
            Label::new("Research").style(|s| s.semibold().font_size(17.0).padding_top(6.0)),
            lookups,
            lemma,
        ))
        .style(|s| s.width_full().max_width(COLUMN).gap(26.0).padding_horiz(24.0).padding_vert(22.0));
    let is_first = Cell::new(true);
    let scroll = Scroll::new(content).scroll_to_view(move || {
        to_lemma.track();
        (!is_first.replace(false)).then_some(place)
    });
    let view = quiet_scroll(scroll)
        .style(move |s| s.size_full().background(theme::surface()).apply_if(!shown.get(), |s| s.hide()));
    (view, first)
}

fn heading(title: &'static str, about: impl Into<String>) -> Stack {
    Stack::vertical()
        .children((
            Label::new(title).style(|s| s.semibold().font_size(13.0)),
            Label::new(about.into()).style(|s| s.color(theme::muted()).font_size(12.5).line_height(1.45).text_wrap()),
        ))
        .style(|s| s.gap(3.0).min_width(0.0))
}

fn section(title: &'static str, about: &'static str, control: impl IntoView + 'static) -> impl IntoView {
    Stack::vertical().children((heading(title, about), control)).style(|s| s.width_full().gap(12.0))
}

/// A theme as a small picture of the window, with its name.
fn choice(name: &'static str, appearance: Appearance) -> Button {
    let is_chosen = Memo::new(move |_| theme::appearance() == appearance);
    let mark = move || if is_chosen.get() { theme::accent_text() } else { Color::TRANSPARENT };
    press_button()
        .children((
            picture(appearance),
            Stack::horizontal()
                .children((
                    Label::new(name).style(|s| s.medium().font_size(12.5)),
                    spacer(),
                    icon(icon::CHECK, 14.0, mark),
                ))
                .style(|s| s.width_full().items_center().padding_horiz(4.0)),
        ))
        .on_click(move |_| theme::set_appearance(appearance))
        .semantics(move |node| {
            node.set_label(if is_chosen.get() { format!("{name} theme, chosen") } else { format!("{name} theme") });
        })
        .style(move |s| {
            s.flex_col()
                .width(168.0)
                .gap(8.0)
                .padding(7.0)
                .padding_bottom(9.0)
                .border_radius(11.0)
                .ring(if is_chosen.get() { theme::accent_line() } else { theme::border() })
                .apply_if(is_chosen.get(), |s| s.background(theme::accent_subtle()))
                .apply_if(!is_chosen.get(), |s| s.hover(|s| s.background(theme::hover())))
                .focus_ring()
        })
}

fn picture(appearance: Appearance) -> impl IntoView {
    let [base, sheet, line, border] = theme::swatch(appearance);
    let pane = move |grow: f32, lines: &'static [f64]| {
        let lines = lines.iter().map(|width| {
            let width = *width;
            Empty::new().style(move |s| s.width(width.pct()).height(3.0).border_radius(1.5).background(line))
        });
        Stack::vertical()
            .children(maybe(Some(
                Stack::vertical().children(lines.collect::<Vec<_>>()).style(|s| s.width_full().gap(5.0)),
            )))
            .style(move |s| {
                s.flex_grow(grow)
                    .flex_basis(0.0)
                    .height_full()
                    .padding(6.0)
                    .border_radius(4.0)
                    .background(sheet)
                    .border(1.0)
                    .border_color(border)
            })
    };
    Stack::horizontal()
        .children((
            pane(1.0, &[70.0, 90.0, 60.0]),
            pane(2.2, &[50.0, 92.0, 84.0, 66.0]),
            pane(2.2, &[60.0, 90.0, 90.0, 72.0]),
        ))
        .style(move |s| {
            s.width_full().height(84.0).gap(4.0).padding(6.0).padding_top(14.0).border_radius(6.0).background(base)
        })
}
