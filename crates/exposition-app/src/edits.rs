//! What Lemma has changed in the files, as it is shown below an answer: each change
//! with what was there before, and the way back from all of them.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use exposition_workspace::changes::{AppliedChange, ChangeSet, ChangeState};
use exposition_workspace::lemma::receipts::Effect as Made;
use floem::AnyView;
use floem::prelude::*;
use floem::text::{Attrs, AttrsList};

use crate::assistant::thread::{Asked, Change};
use crate::assistant::{Assistant, shown};
use crate::shell::Shell;
use crate::theme::{self, StyleExt, Tone};
use crate::widgets::{chip, file_icon, icon, icon_of, press_button, spacer, text};

/// The card of a question. It is there once something was changed.
pub fn card(shell: &Rc<Shell>, asked: &Rc<Asked>) -> impl IntoView + use<> {
    let changes = asked.changes;
    let root = asked.turn.borrow().as_ref().and_then(|turn| turn.root.clone()).unwrap_or_default();
    let stands = Memo::new(move |_| changes.with(|all| all.iter().any(|one| one.stands())));
    let can_redo = Memo::new(move |_| changes.with(|all| all.iter().any(|one| one.can_redo())));
    let title = {
        let root = root.clone();
        move || {
            let (mut files, mut count): (Vec<PathBuf>, usize) = (Vec::new(), 0);
            changes.with(|all| {
                for change in all {
                    count += change.set.get().map_or(1, |set| set.with(|set| set.changes().len().max(1)));
                    let path = change.receipt.with(|one| one.effect.as_ref().map(path_of));
                    files.extend(path.filter(|path| !files.contains(path)));
                }
            });
            let changes = if count == 1 { "1 change".to_owned() } else { format!("{count} changes") };
            match files.as_slice() {
                [only] => format!("{changes} in {}", shown(&root, only)),
                several => format!("{changes} in {} files", several.len()),
            }
        }
    };
    let assistant = shell.assistant.clone();
    let turn = |is_undo: bool| {
        let (assistant, asked) = (assistant.clone(), asked.clone());
        move || if is_undo { assistant.undo_all(&asked) } else { assistant.redo_all(&asked) }
    };
    let (undo, redo) = (
        way(
            icon::UNDO,
            move || if can_redo.get() { "Undo the rest" } else { "Undo" }.into(),
            move || stands.get(),
            turn(true),
        ),
        way(icon::REFRESH, || "Redo".into(), move || can_redo.get(), turn(false)),
    );
    let (shell, one) = (shell.clone(), asked.clone());
    let rows = Stack::vertical()
        .keyed_children(
            move || changes.get(),
            |change| change.receipt.with_untracked(|one| one.operation.clone()),
            move |change| row(&shell, &one, change, &root),
        )
        .style(|s| s.width_full().min_width(0.0));
    Stack::vertical()
        .children((
            Stack::horizontal()
                .children((
                    text(title).style(|s| s.semibold().font_size(13.0).min_width(0.0).text_ellipsis()),
                    spacer(),
                    redo,
                    undo,
                ))
                .style(|s| s.width_full().items_center().gap(6.0).padding_left(12.0).padding_right(6.0).height(40.0)),
            rows,
        ))
        .style(plane)
}

/// A card within an answer.
pub fn plane(s: floem::style::Style) -> floem::style::Style {
    s.width_full()
        .min_width(0.0)
        .border_radius(10.0)
        .background(theme::plane())
        .color(theme::text())
        .ring(theme::border())
}

/// A way back from everything, or forth again, if there is one.
pub fn way(
    svg: &'static str,
    label: impl Fn() -> String + 'static,
    is_there: impl Fn() -> bool + 'static,
    go: impl Fn() + 'static,
) -> impl IntoView {
    let (label, is_there) = (Memo::new(move |_| label()), Memo::new(move |_| is_there()));
    press_button()
        .children((icon(svg, 14.0, theme::text), text(move || label.get())))
        .on_click(move |_| go())
        .semantics(move |node| node.set_label(label.get()))
        .style(move |s| {
            s.height(28.0)
                .gap(6.0)
                .padding_horiz(10.0)
                .items_center()
                .flex_shrink(0.0)
                .border_radius(7.0)
                .font_size(12.5)
                .medium()
                .color(theme::text())
                .background(theme::raised())
                .ring(theme::border_strong().with_alpha(0.55))
                .hover(|s| s.background(theme::hover()))
                .active(|s| s.background(theme::active()))
                .focus_ring()
                .apply_if(!is_there.get(), |s| s.hide())
        })
}

fn path_of(made: &Made) -> PathBuf {
    match made {
        Made::Edit(text) | Made::Figure { text, .. } => text.path.clone(),
        Made::Create { path, .. } | Made::Delete { path, .. } => path.clone(),
        Made::Move { to, .. } => to.clone(),
    }
}

fn row(shell: &Rc<Shell>, asked: &Rc<Asked>, change: Rc<Change>, root: &Path) -> AnyView {
    let Some(effect) = change.receipt.with_untracked(|one| one.effect.clone()) else { return Empty::new().into_any() };
    let whole = |words: String, path: &Path, done: &'static str| {
        let (is_undone, assistant, asked, change) =
            (change.is_undone, shell.assistant.clone(), asked.clone(), change.clone());
        let back = move |is_undo| turn_button(&assistant, &asked, &change, is_undo);
        file_row(shell, words, path, done, is_undone, back(true), back(false))
    };
    match &effect {
        Made::Edit(edited) => texts(shell, &change, edited.path.clone(), shown(root, &edited.path)),
        Made::Figure { picture, text: edited, .. } => Stack::vertical()
            .children((
                whole(format!("Picture {}", shown(root, picture)), picture, "Added"),
                texts(shell, &change, edited.path.clone(), shown(root, &edited.path)),
            ))
            .style(|s| s.width_full().min_width(0.0))
            .into_any(),
        Made::Create { path, .. } => whole(format!("New file {}", shown(root, path)), path, "Made"),
        Made::Move { from, to } => whole(format!("{} is now {}", shown(root, from), shown(root, to)), to, "Moved"),
        Made::Delete { path, .. } => whole(shown(root, path), path, "Deleted"),
    }
}

fn turn_button(
    assistant: &Rc<Assistant>,
    asked: &Rc<Asked>,
    change: &Rc<Change>,
    is_undo: bool,
) -> impl IntoView + use<> {
    let (assistant, asked, change, state) = (assistant.clone(), asked.clone(), change.clone(), change.clone());
    let is_there = Memo::new(move |_| if is_undo { state.stands() } else { state.can_redo() });
    let name = if is_undo { "Undo this" } else { "Redo this" };
    press_button()
        .children(icon(if is_undo { icon::UNDO } else { icon::REFRESH }, 13.0, theme::muted))
        .on_click(move |_| assistant.turn(&asked, &change, is_undo))
        .accessible_label(name)
        .style(move |s| small(s).apply_if(!is_there.get(), |s| s.hide()))
}

fn small(s: floem::style::Style) -> floem::style::Style {
    s.size(22.0, 22.0)
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .border_radius(4.0)
        .hover(|s| s.background(theme::hover()))
        .focus_ring()
}

fn line(s: floem::style::Style) -> floem::style::Style {
    s.width_full()
        .min_width(0.0)
        .gap(6.0)
        .padding_horiz(8.0)
        .padding_vert(6.0)
        .border_top(1.0)
        .border_color(theme::border_subtle())
}

/// Something that became of a whole file.
fn file_row(
    shell: &Rc<Shell>,
    words: String,
    path: &Path,
    done: &'static str,
    is_undone: RwSignal<bool>,
    undo: impl IntoView + 'static,
    redo: impl IntoView + 'static,
) -> AnyView {
    let (shell, at) = (shell.clone(), path.to_path_buf());
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let link = press_button()
        .children((file_icon(&name), Label::new(words.clone()).style(|s| s.medium().min_width(0.0).text_ellipsis())))
        .on_click(move |_| {
            if at.is_file() {
                shell.open(&at);
            }
        })
        .accessible_label(words)
        .style(|s| {
            s.gap(7.0)
                .min_width(0.0)
                .items_center()
                .padding_horiz(6.0)
                .padding_vert(3.0)
                .border_radius(4.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    let state = chip(
        move || if is_undone.get() { icon::UNDO } else { icon::CHECK },
        move || if is_undone.get() { "Undone" } else { done }.into(),
        move || if is_undone.get() { theme::neutral() } else { theme::success() },
    );
    Stack::horizontal()
        .children((link, spacer(), undo, redo, state))
        .style(|s| line(s).items_center().font_size(13.0))
        .into_any()
}

/// The changes of one edit, each with its place.
fn texts(shell: &Rc<Shell>, change: &Rc<Change>, path: PathBuf, name: String) -> AnyView {
    let (shell, set) = (shell.clone(), change.set);
    Stack::vertical()
        .children(move || {
            let Some(set) = set.get() else { return Vec::new() };
            changed(&shell, set, &path, &name)
        })
        .style(|s| s.width_full().min_width(0.0))
        .into_any()
}

/// A row for each change in a text, as it stands now.
pub fn changed(shell: &Rc<Shell>, set: RwSignal<ChangeSet>, path: &Path, name: &str) -> Vec<AnyView> {
    let list = set.with_untracked(|set| set.changes().to_vec());
    list.iter().enumerate().map(|(index, change)| change_row(shell, set, index, change, path, name)).collect()
}

fn change_row(
    shell: &Rc<Shell>,
    set: RwSignal<ChangeSet>,
    index: usize,
    change: &AppliedChange,
    path: &Path,
    name: &str,
) -> AnyView {
    let open = RwSignal::new(false);
    let state =
        Memo::new(move |_| set.with(|set| set.changes().get(index).map_or(ChangeState::Edited, |one| one.state)));
    let range = move || set.with(|set| set.changes().get(index).map(|one| one.range.clone())).unwrap_or_default();
    let place = {
        let (shell, path) = (shell.clone(), path.to_path_buf());
        text(move || match shell.open_file(&path) {
            Some(file) => {
                file.revision.track();
                file.lines(&range())
            }
            None => String::new(),
        })
    };
    let (shell, at) = (shell.clone(), path.to_path_buf());
    let link = press_button()
        .children((
            Label::new(name.to_owned()).style(|s| s.medium().color(theme::text()).min_width(0.0).text_ellipsis()),
            place.style(|s| s.color(theme::subtle()).flex_shrink(0.0)),
        ))
        .on_click(move |_| shell.reveal_in(&at, set.with_untracked(|set| set.changes()[index].range.clone())))
        .accessible_label(format!("Show the change in {name}"))
        .style(|s| {
            s.gap(8.0)
                .min_width(0.0)
                .items_center()
                .padding_horiz(6.0)
                .padding_vert(3.0)
                .border_radius(4.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    let status = chip(
        move || match state.get() {
            ChangeState::Applied => icon::CHECK,
            ChangeState::Undone => icon::UNDO,
            ChangeState::Edited => icon::PENCIL,
        },
        move || {
            match state.get() {
                ChangeState::Applied => "Applied",
                ChangeState::Undone => "Undone",
                ChangeState::Edited => "Edited since",
            }
            .into()
        },
        move || match state.get() {
            ChangeState::Applied => theme::success(),
            ChangeState::Undone => theme::neutral(),
            ChangeState::Edited => theme::info(),
        },
    );
    let toggle = press_button()
        .children(icon_of(
            move || if open.get() { icon::CHEVRON_DOWN } else { icon::CHEVRON_RIGHT },
            14.0,
            theme::muted,
        ))
        .on_click(move |_| open.update(|open| *open = !*open))
        .accessible_label(format!("Compare the change in {name}"))
        .style(small);
    let kept = text(|| "You edited this passage afterwards, so your version stays.".into()).style(move |s| {
        s.width_full()
            .min_width(0.0)
            .text_wrap()
            .color(theme::muted())
            .font_size(12.0)
            .padding_left(32.0)
            .apply_if(state.get() != ChangeState::Edited, |s| s.hide())
    });
    Stack::vertical()
        .children((
            Stack::horizontal()
                .children((toggle, link, spacer(), status))
                .style(|s| s.width_full().min_width(0.0).gap(4.0).items_center().font_size(13.0)),
            kept,
            comparison(&change.before, &change.after)
                .style(move |s| s.width_full().margin_bottom(4.0).apply_if(!open.get(), |s| s.hide())),
        ))
        .style(line)
        .into_any()
}

/// What was there and what is there now, with what differs in colour.
pub fn comparison(before: &str, after: &str) -> Stack {
    let (removed, added) = compare(before, after);
    let sides = [("−", removed, theme::danger as fn() -> Tone), ("+", added, theme::success)];
    let sides = sides.into_iter().filter(|(_, runs, _)| !runs.is_empty());
    Stack::vertical()
        .children(sides.map(|(sign, runs, tone)| diff_side(sign, runs, tone).into_any()).collect::<Vec<_>>())
        .style(|s| s.width_full().min_width(0.0))
}

/// A stretch of text and whether the other side has it too.
type Stretch = (String, bool);

fn diff_side(sign: &'static str, runs: Vec<Stretch>, tone: fn() -> Tone) -> impl IntoView + use<> {
    let family = theme::families(theme::MONO);
    let set = move || {
        let plain = Attrs::new().family(&family).font_size(12.0).color(theme::muted()).line_height(1.5.into());
        let mut attrs = AttrsList::new(plain.clone());
        let mut text = String::new();
        for (run, shared) in &runs {
            let start = text.len();
            text.push_str(run);
            if !shared {
                attrs.add_span(start..text.len(), plain.clone().color(tone().text));
            }
        }
        (text, attrs)
    };
    Stack::horizontal()
        .children((
            Label::new(sign).style(move |s| {
                s.color(tone().text)
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.0)
                    .line_height(1.5)
                    .width(16.0)
                    .flex_shrink(0.0)
            }),
            RichText::new(set).style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).text_wrap()),
        ))
        .style(move |s| s.width_full().items_start().padding_horiz(8.0).padding_vert(5.0).background(tone().plane))
}

/// More words than this are not compared one by one, which would take long.
const MOST: usize = 1_500;

/// Both texts word by word, marking what they share.
fn compare(before: &str, after: &str) -> (Vec<Stretch>, Vec<Stretch>) {
    let a: Vec<&str> = before.split_whitespace().collect();
    let b: Vec<&str> = after.split_whitespace().collect();
    if a.len() > MOST || b.len() > MOST {
        let whole = |text: &str| if text.is_empty() { Vec::new() } else { vec![(text.to_owned(), false)] };
        return (whole(before), whole(after));
    }
    // Length of the longest common run of words from each pair of positions.
    let mut common = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i][j] = if a[i] == b[j] { common[i + 1][j + 1] + 1 } else { common[i + 1][j].max(common[i][j + 1]) };
        }
    }
    let (mut left, mut right): (Vec<Stretch>, Vec<Stretch>) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            push(&mut left, a[i], true);
            push(&mut right, b[j], true);
            i += 1;
            j += 1;
        } else if j == b.len() || (i < a.len() && common[i + 1][j] >= common[i][j + 1]) {
            push(&mut left, a[i], false);
            i += 1;
        } else {
            push(&mut right, b[j], false);
            j += 1;
        }
    }
    (left, right)
}

fn push(runs: &mut Vec<Stretch>, word: &str, shared: bool) {
    let space = !runs.is_empty();
    match runs.last_mut() {
        Some((run, last)) if *last == shared => {
            run.push(' ');
            run.push_str(word);
        }
        _ => {
            if space && let Some((run, _)) = runs.last_mut() {
                run.push(' ');
            }
            runs.push((word.to_owned(), shared));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comparison_marks_only_what_differs() {
        let (removed, added) = compare("on a nonempty\nmetric space", "on a nonempty compact metric space");
        assert_eq!(removed, [("on a nonempty metric space".to_owned(), true)]);
        assert_eq!(
            added,
            [("on a nonempty ".to_owned(), true), ("compact ".to_owned(), false), ("metric space".to_owned(), true)]
        );
    }
}
