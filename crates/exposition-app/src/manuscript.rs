//! The typeset paper: what the reader of its pages is told about its source,
//! and how the pages follow the builds.
//!
//! A new build is shown together with its glyph map once the pages in view are
//! drawn, so what is on screen and what a click finds always belong together.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use exposition_workspace::rehearsal::trace;
use exposition_workspace::tex::{Build, Compiler, Diagnostic, Effort, PageSpan, SourceSpan};
use floem::kurbo::Point;
use floem::prelude::*;

use crate::paper::{BuildState, Paper};
use crate::reader::{self, Desk, Document, Host, Pointed, Reader, Spot};
use crate::session::Session;
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, chip, file_icon, icon, icon_button, maybe, notice, press_button, spacer, text, with_live_tip,
};

/// Changed passages of a file to point out once a build shows them.
struct News {
    path: PathBuf,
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

    /// Point out passages of a file in the next pages that show them.
    pub fn announce(&self, path: PathBuf, revision: u64, ranges: Vec<Range<usize>>) {
        self.news.replace(Some(News { path, revision, ranges }));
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
struct Manuscript(Rc<Session>, Weak<Shell>);

impl Host for Manuscript {
    /// Show the source of the passage, or say why there is none.
    fn double_click(&self, document: &Document, page: usize, x: f64, y: f64) -> bool {
        let session = &self.0;
        let Some(build) = document.build() else { return false };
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

    fn find_references(&self, document: &Document, pointed: &Pointed) {
        if let Some(shell) = self.1.upgrade() {
            shell.find_references_from(&self.0, document, pointed);
        }
    }

    fn is_citation(&self, document: &Document, pointed: &Pointed) -> bool {
        self.1.upgrade().is_some_and(|shell| shell.cites_at(document, pointed).is_some())
    }

    fn open_cited(&self, document: &Document, pointed: &Pointed) {
        if let Some(shell) = self.1.upgrade() {
            shell.open_cited_on_page(&self.0, document, pointed);
        }
    }

    fn open_menu(&self, pointed: Option<Pointed>, at: Point) {
        if let Some(shell) = self.1.upgrade() {
            shell.page_menu(&self.0, pointed, at);
        }
    }

    fn selected(&self) {
        if let (Some(shell), Some((build, span))) = (self.1.upgrade(), self.0.viewer.selected()) {
            shell.assistant.select_on_page(&shell, &build, &span);
        }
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
        trace("pages shown", &format!("revision {}", build.revision));
        // The text of that file which these pages were made of, if it has the news.
        let place = |news: &News| {
            let source = self.0.sources.find(&news.path)?;
            let file = build.file_of(&news.path)?;
            let revision = source.file.revision_of(build.sources[file].hash)?;
            (news.revision <= revision).then_some((source, file, revision))
        };
        let found = viewer.news.borrow().as_ref().and_then(place);
        if let Some((source, file, revision)) = found
            && let Some(news) = viewer.news.take()
        {
            let log = source.file.log();
            let now = |range| log.translate_between(range, news.revision, revision).ok();
            let spans = news.ranges.into_iter().filter_map(now);
            let spans = spans.filter_map(|range| build.span_of_source(&SourceSpan { file, range }));
            viewer.reader.point_out(spans.collect());
        }
    }
}

/// Show each build of the paper as it comes.
pub fn follow(shell: &Rc<Shell>, session: &Rc<Session>) {
    let (viewer, build) = (session.viewer.clone(), session.paper.build);
    viewer.reader.set_host(Rc::new(Manuscript(session.clone(), Rc::downgrade(shell))));
    session.paper.scope.create_effect(move |_| {
        if let Some(build) = build.get() {
            viewer.prepare(build);
        }
    });
}

// Views

pub fn view(shell: &Rc<Shell>, session: Rc<Session>) -> impl IntoView + use<> {
    let paper = session.paper.clone();
    let shown = session.viewer.reader.shown;
    let empty = {
        let paper = paper.clone();
        Stack::vertical()
            .children((text(move || match paper.build_state.get() {
                BuildState::NoToolchain => paper.guidance().into(),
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
            toolbar(shell, &session),
            problems(shell, &session),
            Stack::new()
                .children((reader::view(&session.viewer.reader), empty, notice))
                .style(|s| s.flex_grow(1.0).flex_basis(0.0).min_height(0.0).width_full()),
        ))
        .style(|s| s.size_full().min_width(0.0))
}

/// What the sign beside the name of the paper says.
#[derive(Clone, Copy, PartialEq)]
enum Status {
    /// Nothing can typeset it. This is what it is written in.
    NoCompiler(&'static str),
    Compiling,
    NotBuilt,
    /// Something was saved since, and the researcher says when to compile.
    Outdated,
    Failed,
    /// So many references, or a part of the paper, are missing in the pages.
    Unresolved(usize),
    Built,
}

impl Status {
    fn sign(self) -> &'static str {
        match self {
            Self::Compiling => icon::LOADER,
            Self::Built => icon::CIRCLE_CHECK,
            Self::Unresolved(_) => icon::INFO,
            Self::NotBuilt | Self::Outdated => icon::HISTORY,
            Self::Failed | Self::NoCompiler(_) => icon::CIRCLE_X,
        }
    }

    fn label(self) -> String {
        match self {
            Self::Unresolved(count) => return format!("{count} unresolved"),
            Self::NoCompiler(language) => return format!("No {language}"),
            Self::Compiling => "Compiling",
            Self::Built => "Built",
            Self::NotBuilt => "Not built",
            Self::Outdated => "Out of date",
            Self::Failed => "Build failed",
        }
        .into()
    }

    fn tone(self) -> theme::Tone {
        match self {
            Self::Compiling | Self::NotBuilt | Self::Outdated => theme::neutral(),
            Self::Built => theme::success(),
            Self::Unresolved(_) => theme::warning(),
            Self::Failed | Self::NoCompiler(_) => theme::danger(),
        }
    }
}

/// A pane that has no room for words beside its controls.
const NARROW: f64 = 420.0;

/// Whether a build is worth a word. Most are over before a reader could take in
/// that they run.
pub fn runs_long(building: impl Fn() -> Option<RwSignal<bool>> + 'static) -> RwSignal<bool> {
    let slow = RwSignal::new(false);
    Effect::new(move |_| match building() {
        Some(building) if building.get() => {
            Timer::after(Duration::from_millis(500), move || slow.set(building.try_get_untracked().unwrap_or(false)));
        }
        _ => slow.set(false),
    });
    slow
}

fn toolbar(shell: &Rc<Shell>, session: &Rc<Session>) -> impl IntoView + use<> {
    let paper = session.paper.clone();
    let reader = session.viewer.reader.clone();
    let width = RwSignal::new(600.0);
    let building = paper.building;
    let slow = runs_long(move || Some(building));
    let status = {
        let (state, outdated, build) = (paper.build_state, paper.outdated, paper.build);
        let language = paper.language();
        Memo::new(move |_| match state.get() {
            BuildState::NoToolchain => Status::NoCompiler(language),
            _ if slow.get() => Status::Compiling,
            _ if outdated.get() => Status::Outdated,
            BuildState::NotBuilt => Status::NotBuilt,
            BuildState::Failed(_) => Status::Failed,
            BuildState::Built => {
                let lacking = |build: &Arc<Build>| build.warnings.iter().filter(|one| one.is_unresolved).count();
                match build.with(|build| build.as_ref().map_or(0, lacking)) {
                    0 => Status::Built,
                    count => Status::Unresolved(count),
                }
            }
        })
    };
    // A text that is being written often cannot be typeset for a moment, up to twenty times
    // a minute. That the pages are older is shown at once, but only by the sign and its
    // colour, so that nothing moves. Words follow if it lasts.
    let is_behind = {
        let paper = paper.clone();
        Memo::new(move |_| matches!(status.get(), Status::Built | Status::Unresolved(_)) && paper.is_behind())
    };
    let tone = move || if is_behind.get() { theme::neutral() } else { status.get().tone() };
    // The sign and its colour are enough in a narrow pane.
    let label = move || if width.get() < 520.0 { String::new() } else { status.get().label() };
    let sign = press_button().children((
        chip(move || if is_behind.get() { icon::HISTORY } else { status.get().sign() }, label, tone),
        icon(icon::CHEVRON_DOWN, 12.0, theme::subtle).style(move |s| s.apply_if(width.get() < NARROW, |s| s.hide())),
    ));
    let (place, menu) = (sign.id(), shell.clone());
    let sign = sign
        .on_click(move |_| {
            let below = place.visual_rect();
            menu.pages_menu(Point::new(below.x0, below.y1 + 4.0));
        })
        .semantics(move |node| {
            let older = if is_behind.get() { ", but these pages are of an earlier text" } else { "" };
            node.set_label(format!("{}{older}, compile and export", status.get().label()));
        })
        .style(|s| {
            s.gap(3.0)
                .padding(3.0)
                .items_center()
                .flex_shrink(0.0)
                .border_radius(7.0)
                .hover(|s| s.background(theme::hover()))
                .focus_ring()
        });
    let sign = with_live_tip(sign, move || {
        let older = if is_behind.get() { "These pages are of an earlier text. " } else { "" };
        format!("{older}Compile and export")
    });
    let (rebuild, keys, pages) = (session.clone(), reader.clone(), reader.clone());
    let pdf = paper.path().with_extension("pdf");
    let pdf = pdf.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let whole = pdf.clone();
    Stack::horizontal()
        .children((
            with_live_tip(file_icon(&pdf), move || whole.clone()),
            // Too little of the name is left in a narrow pane.
            Label::new(pdf).style(move |s| {
                let s = s.semibold().font_size(13.0).min_width(0.0).text_ellipsis();
                s.apply_if(width.get() < NARROW, |s| s.hide())
            }),
            sign,
            spacer(),
            reader::controls(&reader, move || width.get()),
            icon_button(icon::REFRESH, "Compile again (F5)", move || {
                rebuild.compile(Effort::Again);
                pages.keep_keyboard();
            }),
        ))
        .on_event_cont(listener::LayoutChanged, move |_, e| width.set(e.new_box.width()))
        .on_event(listener::KeyDown, move |cx, e| keys.on_key(cx, &e.event))
        .style(move |s| {
            s.height(theme::PANE_HEADER)
                .width_full()
                .flex_shrink(0.0)
                .gap(if width.get() < NARROW { 3.0 } else { 6.0 })
                .padding_left(14.0)
                .padding_right(6.0)
                .items_center()
                .border_bottom(1.0)
                .border_color(theme::border_subtle())
        })
}

/// What is wrong when a build failed, above the pages of the last good one.
fn problems(shell: &Rc<Shell>, session: &Rc<Session>) -> impl IntoView + use<> {
    let paper = session.paper.clone();
    let state = paper.build_state;
    let (shell, session) = (shell.clone(), session.clone());
    let viewer = session.viewer.clone();
    let height = Cell::new(0.0);
    let width = RwSignal::new(600.0);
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
            let (rebuild, asked, output) = (session.clone(), session.clone(), shell.clone());
            // A package may work only with another one.
            let (used, _) = session.paper.compiler();
            let wanted = errors.iter().find_map(|error| Compiler::wanted_by(&error.message));
            let wanted = wanted.filter(|one| *one != used && session.paper.compilers().contains(one));
            let switch = wanted.map(|wanted| {
                let choose = move || asked.paper.choose_compiler(wanted);
                button(None, move || format!("Use {}", wanted.name()), Emphasis::Plain, || true, choose)
            });
            vec![
                Stack::horizontal()
                    .children((
                        icon(icon::HISTORY, 16.0, || theme::warning().text),
                        Stack::vertical()
                            .children((Stack::horizontal()
                                .children((
                                    Label::new(title)
                                        .style(|s| s.semibold().color(theme::text()).min_width(0.0).text_ellipsis()),
                                    spacer(),
                                ))
                                .children(maybe(switch))
                                .children((
                                    button(
                                        None,
                                        || "Output".into(),
                                        Emphasis::Quiet,
                                        || true,
                                        move || {
                                            output.show_output();
                                        },
                                    ),
                                    button(
                                        Some(icon::REFRESH),
                                        || "Compile again".into(),
                                        Emphasis::Quiet,
                                        || true,
                                        move || rebuild.compile(Effort::Again),
                                    )
                                    // The one above does the same.
                                    .style(move |s| s.apply_if(width.get() < NARROW, |s| s.hide())),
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
            if e.new_box.width() > 0.0 {
                width.set(e.new_box.width());
            }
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

fn problem(session: &Rc<Session>, error: &Diagnostic) -> impl IntoView + use<> {
    let place = session.place_of(error);
    let context = error.context.clone().unwrap_or_default();
    let (session, problem) = (session.clone(), error.clone());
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
        .on_click(move |_| session.reveal_problem(&problem))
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
