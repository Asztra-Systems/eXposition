//! The typeset paper: what the reader of its pages is told about its source,
//! and how the pages follow the builds.
//!
//! A new build is shown together with its glyph map once the pages in view are
//! drawn, so what is on screen and what a click finds always belong together.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::tex::{Build, PageSpan, SourceSpan};
use floem::prelude::*;

use crate::paper::{BuildState, Paper};
use crate::reader::{self, Desk, Document, Host, Reader, Spot};
use crate::session::Session;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, chip, file_icon, icon, icon_button, maybe, notice, press_button, spacer, text, with_live_tip,
};

/// Changed passages of the main document to point out once a build shows them.
struct News {
    revision: u64,
    ranges: Vec<Range<usize>>,
}

/// The pages of the paper.
pub struct Viewer {
    paper: Rc<Paper>,
    pub reader: Rc<Reader>,
    news: RefCell<Option<News>>,
    /// Counts the builds that were to be shown.
    turn: Cell<u64>,
}

impl Viewer {
    pub fn new(paper: Rc<Paper>, desk: Desk) -> Rc<Self> {
        let reader = Reader::new(paper.scope, desk, paper.path());
        Rc::new(Self { paper, reader, news: RefCell::default(), turn: Cell::new(0) })
    }

    /// Read the links of a new build, then hand it to the reader.
    fn prepare(self: &Rc<Self>, build: Arc<Build>) {
        let turn = self.turn.get() + 1;
        self.turn.set(turn);
        let this = self.clone();
        let read = self.paper.scope.create_sender(move |document: Arc<Document>| {
            if this.turn.get() == turn {
                this.reader.bring(document);
            }
        });
        std::thread::spawn(move || read(Arc::new(Document::of_build(build))));
    }

    /// Let go of the pages, and of what is still being prepared.
    pub fn close(&self) {
        self.turn.set(self.turn.get() + 1);
        self.reader.close();
    }

    /// Point out passages in the next pages that show them.
    pub fn announce(&self, revision: u64, ranges: Vec<Range<usize>>) {
        self.news.replace(Some(News { revision, ranges }));
    }

    /// The selected text with the build it was selected in.
    pub fn selected(&self) -> Option<(Arc<Build>, PageSpan)> {
        let (document, span) = self.reader.selected()?;
        Some((document.build()?.clone(), span))
    }

    pub fn clear_selection(&self) {
        self.reader.clear_selection();
    }
}

/// What the manuscript adds to its reader.
struct Manuscript(Rc<Session>);

impl Host for Manuscript {
    /// Show the source of the passage, or say why there is none.
    fn double_click(&self, page: usize, x: f64, y: f64) -> bool {
        let session = &self.0;
        let Some(shown) = session.viewer.reader.shown.get_untracked() else { return false };
        let Some(build) = shown.document.build() else { return false };
        let Some(view) = build.pages.get(page).filter(|view| view.is_on_text(x, y)) else { return false };
        session.viewer.reader.leave_full();
        match view.source_at(x, y) {
            Some(span) => session.reveal_source(build, span),
            None if build.detached => {
                session.tell("These pages are older than the source. Try again once the paper compiles.");
            }
            None => session.tell("This text is generated. It has no source to show."),
        }
        true
    }

    fn reveals(&self) -> bool {
        true
    }

    fn selected(&self) {
        self.0.attach_selection();
    }

    /// The first line in view stays where it is on the screen.
    fn carry(&self, from: &Document, to: &Document, spot: Spot) -> Option<Spot> {
        let (old, new) = (from.build()?, to.build()?);
        if spot.page == 0 && spot.y <= 0.0 {
            return Some(spot);
        }
        // A file may be left out of the new pages. Then the next one tells.
        let anchors = old.anchors_below(spot.page, spot.y);
        let found = anchors.into_iter().find_map(|anchor| {
            let (file, offset) = self.0.follow_offset(old, new, anchor.file, anchor.offset)?;
            Some((anchor, new.place_of(file, offset, anchor.page)?))
        });
        let (anchor, (page, y)) = found?;
        // The line may be on the page after the one that the view begins on.
        let begins_on = page.checked_sub(anchor.page - spot.page)?;
        let taller = new.pages[begins_on].height - old.pages[spot.page].height;
        let moved = y - anchor.y + if anchor.page > spot.page { taller } else { 0.0 };
        Some(Spot { page: begins_on, y: spot.y + moved, ..spot })
    }

    /// The selection, if its text is unchanged.
    fn carry_span(&self, from: &Document, to: &Document, span: PageSpan) -> Option<PageSpan> {
        let (old, new) = (from.build()?, to.build()?);
        new.span_of_source(&self.0.follow_span(old, new, old.span_source(&span)?)?)
    }

    fn shown(&self) {
        let viewer = &self.0.viewer;
        let Some(shown) = viewer.reader.shown.get_untracked() else { return };
        let Some(build) = shown.document.build() else { return };
        let news = viewer.news.borrow_mut().take_if(|news| news.revision <= build.revision);
        if let Some(news) = news {
            let log = self.0.paper.log();
            let now = |range| log.translate_between(range, news.revision, build.revision).ok();
            let spans = news.ranges.into_iter().filter_map(now);
            let spans = spans.filter_map(|range| build.span_of_source(&SourceSpan { file: 0, range }));
            viewer.reader.point_out(spans.collect());
        }
    }
}

/// Show each build of the paper as it comes.
pub fn follow(session: &Rc<Session>) {
    let (viewer, build) = (session.viewer.clone(), session.paper.build);
    viewer.reader.set_host(Rc::new(Manuscript(session.clone())));
    session.paper.scope.create_effect(move |_| {
        if let Some(build) = build.get() {
            viewer.prepare(build);
        }
    });
}

// Views

pub fn view(session: Rc<Session>) -> impl IntoView {
    let paper = session.paper.clone();
    let shown = session.viewer.reader.shown;
    let empty = {
        let paper = paper.clone();
        Stack::vertical()
            .children((text(move || match paper.build_state.get() {
                BuildState::NoToolchain => exposition_workspace::tex::toolchain::GUIDANCE.into(),
                BuildState::Failed(_) => "No pages yet. They appear once the paper compiles.".into(),
                _ => format!("Typesetting {}…", paper.name()),
            })
            .style(|s| s.color(theme::muted()).max_width(420.0).line_height(1.5).text_wrap()),))
            .style(move |s| {
                s.absolute()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .apply_if(shown.with(Option::is_some), |s| s.hide())
            })
    };
    // Such as why a double-click shows nothing.
    let message = session.notice;
    let notice = notice(move || message.get());
    Stack::vertical()
        .children((
            toolbar(&session),
            problems(&session),
            Stack::new()
                .children((reader::view(&session.viewer.reader), empty, notice))
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_height(0.0).width_full()),
        ))
        .style(|s| s.size_full().min_width(0.0))
}

fn toolbar(session: &Rc<Session>) -> impl IntoView + use<> {
    let paper = session.paper.clone();
    let reader = session.viewer.reader.clone();
    let width = RwSignal::new(600.0);
    // Most builds are over before a reader could take in that they run.
    let slow = RwSignal::new(false);
    let building = paper.building;
    Effect::new(move |_| {
        if !building.get() {
            slow.set(false);
            return;
        }
        Timer::after(Duration::from_millis(500), move || slow.set(building.get_untracked()));
    });
    let status = {
        let (building, state) = (slow, paper.build_state);
        chip(
            move || match (building.get(), state.get()) {
                (true, _) => icon::LOADER,
                (_, BuildState::Built) => icon::CIRCLE_CHECK,
                (_, BuildState::NotBuilt) => icon::HISTORY,
                _ => icon::CIRCLE_X,
            },
            move || {
                match (building.get(), state.get()) {
                    // The sign and its colour are enough in a narrow pane.
                    _ if width.get() < 520.0 => "",
                    (true, _) => "Building",
                    (_, BuildState::Built) => "Built",
                    (_, BuildState::NotBuilt) => "Not built",
                    (_, BuildState::NoToolchain) => "No LaTeX",
                    (_, BuildState::Failed(_)) => "Build failed",
                }
                .into()
            },
            move || match (building.get(), state.get()) {
                (true, _) | (_, BuildState::NotBuilt) => theme::neutral(),
                (_, BuildState::Built) => theme::success(),
                _ => theme::danger(),
            },
        )
    };
    let (rebuild, keys, pages) = (paper.clone(), reader.clone(), reader.clone());
    let pdf = format!("{}.pdf", paper.name().trim_end_matches(".tex"));
    let whole = pdf.clone();
    Stack::horizontal()
        .children((
            with_live_tip(file_icon(&pdf), move || whole.clone()),
            // Too little of the name is left in a narrow pane.
            Label::new(pdf).style(move |s| {
                let s = s.semibold().font_size(13.0).min_width(0.0).text_ellipsis();
                s.apply_if(width.get() < 420.0, |s| s.hide())
            }),
            status,
            spacer(),
            reader::controls(&reader, move || width.get()),
            icon_button(icon::REFRESH, "Build again", move || {
                rebuild.rebuild();
                pages.keep_keyboard();
            }),
        ))
        .on_event_cont(listener::LayoutChanged, move |_, e| width.set(e.new_box.width()))
        .on_event(listener::KeyDown, move |cx, e| keys.on_key(cx, &e.event))
        .style(|s| {
            s.height(theme::PANE_HEADER)
                .width_full()
                .flex_shrink(0.0)
                .gap(6.0)
                .padding_left(14.0)
                .padding_right(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(theme::border_subtle())
        })
}

/// What is wrong when a build failed, above the pages of the last good one.
fn problems(session: &Rc<Session>) -> impl IntoView + use<> {
    let paper = session.paper.clone();
    let state = paper.build_state;
    let session = session.clone();
    let viewer = session.viewer.clone();
    let height = Cell::new(0.0);
    let failed = Memo::new(move |_| match state.get() {
        BuildState::Failed(errors) => Some(errors),
        _ => None,
    });
    Stack::vertical()
        .children(move || {
            let Some(errors) = failed.get() else { return Vec::new() };
            let stale = session.paper.build.with_untracked(Option::is_some);
            let title = if stale { "Showing pages from an earlier revision" } else { "The paper did not compile" };
            let more = errors.len().saturating_sub(3);
            let rows: Vec<_> = errors.iter().take(3).map(|error| problem(&session, error)).collect();
            let rebuild = session.paper.clone();
            vec![
                Stack::horizontal()
                    .children((
                        icon(icon::HISTORY, 16.0, || theme::warning().text),
                        Stack::vertical()
                            .children((Stack::horizontal()
                                .children((
                                    Label::new(title).style(|s| s.semibold().color(theme::text()).min_width(0.0)),
                                    spacer(),
                                    button(
                                        Some(icon::REFRESH),
                                        || "Rebuild".into(),
                                        Emphasis::Quiet,
                                        || true,
                                        move || rebuild.rebuild(),
                                    ),
                                ))
                                // The button is higher than the words, which keep their place.
                                .style(|s| s.width_full().gap(8.0).items_center().height(17.0)),))
                            .children(rows)
                            .children(maybe((more > 0).then(|| {
                                Label::new(format!("and {more} more"))
                                    .style(|s| s.color(theme::muted()).font_size(12.0))
                            })))
                            .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_width(0.0).gap(5.0)),
                    ))
                    .style(|s| {
                        s.width_full()
                            .gap(10.0)
                            .padding_horiz(14.0)
                            .padding_vert(10.0)
                            .items_start()
                            .background(theme::warning().plane)
                            .border_bottom(1.0)
                            .border_color(theme::warning().border)
                    }),
            ]
        })
        // The text being read stays where it is when this appears or goes.
        .on_event_cont(listener::LayoutChanged, move |_, e| {
            // Out of sight it has no height, and the pages stay where they are.
            if !viewer.reader.visible.get_untracked() {
                return;
            }
            let before = height.replace(e.new_box.height());
            // On a whole screen nothing of this is seen.
            if before != height.get() && !viewer.reader.is_full() {
                viewer.reader.shift(height.get() - before);
            }
        })
        .style(|s| s.width_full().flex_shrink(0.0))
}

fn problem(session: &Rc<Session>, error: &exposition_workspace::tex::Diagnostic) -> impl IntoView + use<> {
    let file = error.file.clone();
    let name = session.sources.name(file.as_deref().unwrap_or(&session.paper.path()));
    let place = match error.line {
        Some(line) => format!("{name}:{line}"),
        None => name,
    };
    let context = error.context.clone().unwrap_or_default();
    let (line, compiled) = (error.line, error.place.clone());
    let session = session.clone();
    let name = format!("{} {place}", error.message);
    press_button()
        .children((
            icon(icon::CIRCLE_X, 14.0, || theme::danger().text),
            // Whole, since nothing else tells what is wrong.
            Label::new(error.message.clone())
                .style(|s| s.color(theme::text()).line_height(1.35).min_width(0.0).text_wrap()),
            Label::new(place).style(|s| {
                s.color(theme::muted())
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.0)
                    .line_height(1.46)
                    .flex_shrink(0.0)
            }),
            Label::new(context).style(|s| {
                // Takes what the message leaves.
                s.color(theme::subtle())
                    .flex_grow(1.0)
                    .flex_basis(0.0)
                    .font_family(theme::MONO.to_owned())
                    .font_size(12.0)
                    .line_height(1.46)
                    .min_width(0.0)
                    .text_ellipsis()
            }),
        ))
        .on_click(move |_| {
            if let Some(line) = line {
                session.reveal_line(file.as_deref(), line, compiled.as_ref());
            }
        })
        .accessible_label(name)
        .style(|s| {
            s.gap(8.0)
                .items_start()
                .min_width(0.0)
                .max_width_full()
                .padding_horiz(4.0)
                .padding_vert(2.0)
                .margin_left(-4.0)
                .border_radius(4.0)
                .hover(|s| s.background(theme::warning().border.with_alpha(0.5)))
                .focus_ring()
        })
}
