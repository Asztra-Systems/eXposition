//! What the window begins with, the form of a new paper, the menu of the project,
//! and what a project says that has no main document.

use std::path::{MAIN_SEPARATOR, Path, PathBuf};
use std::rc::Rc;

use exposition_workspace::arrange;
use exposition_workspace::os;
use exposition_workspace::project::{self, Kind};
use floem::kurbo::Point;
use floem::prelude::*;
use floem::views::PlaceholderTextClass;
use floem::{AnyView, FileDialog, FileSpec};

use crate::explorer::{self, choose, folder_name};
use crate::menu::Menu;
use crate::opening::Wanted;
use crate::over::{Over, sheet, stop_button};
use crate::palette::Purpose;
use crate::projects::Project;
use crate::reader::is_same;
use crate::shell::Shell;
use crate::theme::{self, StyleExt};
use crate::widgets::{
    Emphasis, button, icon, icon_button, maybe, press_button, quiet_scroll, segment, segment_row, spacer, text,
    with_live_tip,
};

/// The projects that the start view shows, and those the menu does.
const SHOWN: usize = 8;
const IN_MENU: usize = 5;
const COLUMN: f64 = 540.0;

// What can be done

impl Shell {
    /// Read the recent projects again, and see on a thread which are there.
    pub fn load_recents(self: &Rc<Self>) {
        let recents: Vec<Project> = self.projects.recent().into_iter().take(SHOWN + 1).collect();
        let folders: Vec<PathBuf> = recents.iter().map(|one| one.folder.clone()).collect();
        if self.recents.with_untracked(|known| **known != recents) {
            self.recents.set(Rc::new(recents));
        }
        let missing = self.missing;
        let seen = self.scope.create_sender(move |gone: Vec<PathBuf>| {
            if missing.with_untracked(|known| *known != gone) {
                missing.set(gone);
            }
        });
        // A drive that is not there can keep one waiting.
        std::thread::spawn(move || seen(folders.into_iter().filter(|folder| !folder.is_dir()).collect()));
    }

    pub fn choose_folder(self: &Rc<Self>) {
        let dialog = FileDialog::new().title("Open a project folder").select_directories();
        choose(dialog, self, |shell, path| shell.open(path));
    }

    pub fn choose_file(self: &Rc<Self>) {
        let kinds = vec![
            FileSpec { name: "Papers, Lean and text", extensions: &["tex", "typ", "pdf", "lean", "bib", "md", "txt"] },
            FileSpec { name: "All files", extensions: &["*"] },
        ];
        choose(FileDialog::new().title("Open a file").allowed_types(kinds), self, |shell, path| shell.open(path));
    }

    fn resume(self: &Rc<Self>, folder: &Path) {
        if folder.is_dir() {
            return self.enter(folder, Wanted::default());
        }
        self.trouble.set(Some(format!("{} is not there now.", folder.display())));
        self.load_recents();
    }

    /// The folder of a project was moved or renamed by something else.
    fn locate(self: &Rc<Self>, folder: &Path) {
        let dialog = FileDialog::new().title(format!("Where is {} now?", folder_name(folder))).select_directories();
        let before = folder.to_path_buf();
        choose(dialog, self, move |shell, path| {
            shell.projects.moved(&before, path);
            // For Lemma it is the same project, with the same conversations.
            let _ = shell.state.project_moved(&before, path);
            let moved = shell.notes_move_with_project(&before, path);
            shell.enter(path, Wanted::default());
            if let Err(reason) = moved {
                shell.trouble.set(Some(reason));
            }
        });
    }

    fn forget(self: &Rc<Self>, folder: &Path) {
        self.projects.forget(folder);
        self.trouble.set(None);
        self.load_recents();
    }

    pub fn new_paper(self: &Rc<Self>) {
        let scope = self.scope.create_child();
        let location = self.projects.place_for_papers().or_else(os::documents).unwrap_or_default();
        self.show_over(Over::NewPaper(Rc::new(NewPaper {
            name: scope.create_rw_signal(String::new()),
            location: scope.create_rw_signal(location),
            language: scope.create_rw_signal(self.projects.language_for_papers()),
            trouble: scope.create_rw_signal(None),
        })));
    }

    /// The menu below the name of the project.
    pub fn project_menu(self: &Rc<Self>, at: Point) {
        self.load_recents();
        let folder = self.sources.folder.get_untracked();
        let mut menu = Menu::default()
            .row("New paper…", "", |shell| shell.new_paper())
            .row("Open folder…", "", |shell| shell.choose_folder())
            .row("Open file…", "", |shell| shell.choose_file())
            .rule();
        let recents = self.recents.get_untracked();
        let is_here = |one: &&Project| folder.as_ref().is_some_and(|folder| is_same(folder, &one.folder));
        let others: Vec<PathBuf> =
            recents.iter().filter(|one| !is_here(one)).take(IN_MENU).map(|one| one.folder.clone()).collect();
        for (other, place) in others.iter().zip(project::tell_apart(&others)) {
            let name = folder_name(other);
            let label = place.map_or_else(|| name.clone(), |place| format!("{name} in {place}"));
            let other = other.clone();
            menu = menu.row(label, "", move |shell| shell.resume(&other));
        }
        menu = menu.rule();
        if self.session.with_untracked(Option::is_some) {
            menu = self.with_exports(menu).rule();
        }
        if let Some(folder) = folder {
            menu = menu
                .row("Find a file…", "Ctrl+P", |shell| shell.find_file(Purpose::Open))
                .row("Choose the main document…", "", |shell| shell.find_file(Purpose::Main))
                .row("Find a statement…", "Ctrl+T", |shell| shell.find_statement())
                .row("Find a formula…", "Ctrl+Shift+M", |shell| shell.find_formula())
                .row("History", "Ctrl+Shift+H", |shell| shell.open_history())
                .row("Reveal project in File Explorer", "", move |_| _ = os::reveal(&folder))
                .rule();
        }
        // A PDF on its own is no project.
        let close = if self.sources.folder.with_untracked(Option::is_some) { "Close project" } else { "Close" };
        self.show_menu(menu.row(close, "", |shell| shell.close_project()), at);
    }
}

// The start view

pub fn view(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let recents = shell.recents;
    let has_recents = Memo::new(move |_| recents.with(|recents| !recents.is_empty()));
    let title = text(move || {
        if has_recents.get() { "Continue where you were" } else { "Start a paper, or open work you have" }.into()
    })
    .style(|s| s.semibold().font_size(19.0));
    let latest = {
        let shell = shell.clone();
        Stack::new()
            .children(move || {
                let latest = recents.with(|recents| recents.first().cloned());
                maybe(latest.map(|project| latest_row(&shell, &project)))
            })
            .style(move |s| s.width_full().apply_if(!has_recents.get(), |s| s.hide()))
    };
    let actions = {
        let [new, folder, file, lemma] = std::array::from_fn(|_| shell.clone());
        Stack::vertical()
            .children((
                action(icon::FILE_PLUS, "New paper", "A folder with a first page to write on", move || new.new_paper()),
                action(icon::FOLDER_OPEN, "Open folder", "Work you already have, left as it is", move || {
                    folder.choose_folder();
                }),
                action(icon::BOOK_OPEN, "Open file", "A paper, a PDF or a Lean file", move || file.choose_file()),
                action(icon::BOT, "Ask Lemma", "Without a project, and without any of your files", move || {
                    lemma.show_lemma();
                }),
            ))
            .style(|s| s.width_full().gap(2.0))
    };
    let others = {
        let shell = shell.clone();
        Stack::vertical()
            .children(move || {
                let others: Vec<Project> = recents.with(|all| all.iter().skip(1).take(SHOWN - 1).cloned().collect());
                others.iter().map(|project| recent_row(&shell, project).into_any()).collect::<Vec<_>>()
            })
            .style(|s| s.width_full().gap(2.0))
    };
    let earlier = Stack::vertical()
        .children((Label::new("Earlier").style(|s| s.color(theme::muted()).medium().padding_left(10.0)), others))
        .style(move |s| s.width_full().gap(6.0).apply_if(recents.with(|all| all.len() < 2), |s| s.hide()));
    let trouble = shell.trouble;
    let says = text(move || trouble.get().unwrap_or_default()).style(move |s| {
        let tone = theme::danger();
        s.width_full()
            .color(tone.text)
            .background(tone.plane)
            .ring(tone.border)
            .border_radius(8.0)
            .padding_horiz(12.0)
            .padding_vert(8.0)
            .line_height(1.45)
            .text_wrap()
            .apply_if(trouble.with(Option::is_none), |s| s.hide())
    });
    let column = Stack::vertical()
        .children((title, says, latest, actions, earlier))
        .style(|s| s.width(COLUMN).max_width(92.pct()).gap(20.0).padding_vert(36.0).flex_shrink(0.0));
    let page = Stack::vertical().children(column).style(|s| {
        s.width_full().min_height_full().items_center().justify_center().flex_shrink(0.0).padding_bottom(40.0)
    });
    Stack::new()
        .children(quiet_scroll(Scroll::new(page)).style(|s| s.size_full()))
        .style(|s| s.sheet(theme::surface()).size_full())
}

/// One way to begin.
fn action(svg: &'static str, name: &'static str, about: &'static str, act: impl Fn() + 'static) -> impl IntoView {
    press_button()
        .children((
            icon(svg, 17.0, theme::accent_text),
            Label::new(name).style(|s| s.medium().font_size(13.5).width(96.0).flex_shrink(0.0)),
            Label::new(about).style(|s| s.color(theme::muted()).min_width(0.0).text_ellipsis()),
        ))
        .on_click(move |_| act())
        .accessible_label(format!("{name}. {about}"))
        .style(|s| {
            s.width_full()
                .height(42.0)
                .gap(12.0)
                .padding_horiz(10.0)
                .items_center()
                .border_radius(8.0)
                .hover(|s| s.background(theme::hover()))
                .active(|s| s.background(theme::active()))
                .focus_ring()
        })
}

fn is_missing(shell: &Rc<Shell>, folder: &Path) -> Memo<bool> {
    let (missing, folder) = (shell.missing, folder.to_path_buf());
    Memo::new(move |_| missing.with(|missing| missing.contains(&folder)))
}

/// Where a project is, without its own name.
fn place(folder: &Path, room: usize) -> String {
    shortened(folder.parent().unwrap_or(folder), room)
}

/// Of a long path the middle is left out, since its end tells folders apart.
pub fn shortened(place: &Path, room: usize) -> String {
    let whole = place.display().to_string();
    let parts: Vec<_> = place.components().collect();
    let count = |text: &str| text.chars().count();
    if count(&whole) <= room || parts.len() < 4 {
        return whole;
    }
    let first: PathBuf = parts[..2].iter().collect();
    let shorten = |from: usize| {
        let end: PathBuf = parts[from..].iter().collect();
        let first = first.display().to_string();
        let first = first.trim_end_matches(MAIN_SEPARATOR);
        format!("{first}{MAIN_SEPARATOR}…{MAIN_SEPARATOR}{}", end.display())
    };
    (3..parts.len()).map(shorten).find(|short| count(short) <= room).unwrap_or_else(|| shorten(parts.len() - 1))
}

/// The project that was open last. One press goes on with it.
fn latest_row(shell: &Rc<Shell>, project: &Project) -> impl IntoView + use<> {
    let folder = project.folder.clone();
    let gone = is_missing(shell, &folder);
    let shown = folder.clone();
    let names = Stack::vertical()
        .children((
            Label::new(folder_name(&folder)).style(|s| s.semibold().font_size(15.0).max_width_full().text_ellipsis()),
            text(move || place(&shown, if gone.get() { 40 } else { 56 }))
                .style(|s| s.color(theme::muted()).font_size(12.5).max_width_full().text_ellipsis()),
        ))
        .style(|s| s.gap(3.0).flex_grow(1.0).flex_basis(0.0).min_width(0.0));
    let resume = {
        let (shell, folder) = (shell.clone(), folder.clone());
        button(None, || "Resume".into(), Emphasis::Primary, || true, move || shell.resume(&folder))
    };
    let resume = Stack::new().children(resume).style(move |s| s.apply_if(gone.get(), |s| s.hide()));
    let row = Stack::horizontal()
        .children((icon(icon::FOLDER, 19.0, theme::muted), names, resume, missing_controls(shell, &folder, gone)))
        .children(vec![remove(shell, &folder, gone)])
        .style(|s| {
            s.width_full()
                .height(66.0)
                .gap(12.0)
                .padding_left(14.0)
                .padding_right(8.0)
                .items_center()
                .border_radius(10.0)
                .background(theme::raised())
                .ring(theme::border())
        });
    let whole = folder.display().to_string();
    with_live_tip(row, move || whole.clone()).style(|s| s.width_full())
}

fn recent_row(shell: &Rc<Shell>, project: &Project) -> impl IntoView + use<> {
    let folder = project.folder.clone();
    let gone = is_missing(shell, &folder);
    let (opens, opened) = (shell.clone(), folder.clone());
    let color = move || if gone.get() { theme::subtle() } else { theme::text() };
    let open = press_button()
        .children((
            icon(icon::FOLDER, 16.0, theme::subtle),
            Label::new(folder_name(&folder))
                .style(move |s| s.color(color()).medium().max_width(230.0).flex_shrink(0.0).text_ellipsis()),
            Label::new(place(&folder, 44))
                .style(|s| s.color(theme::subtle()).font_size(12.0).min_width(0.0).text_ellipsis()),
        ))
        .on_click(move |_| opens.resume(&opened))
        .accessible_label(format!("Open {}, in {}", folder_name(&folder), place(&folder, 200)))
        .style(|s| {
            s.height_full()
                .flex_grow(1.0)
                .flex_basis(0.0)
                .min_width(0.0)
                .gap(10.0)
                .items_center()
                .border_radius(8.0)
                .padding_left(10.0)
                .focus_ring()
        });
    let whole = folder.display().to_string();
    let open = with_live_tip(open, move || whole.clone())
        .style(|s| s.height_full().flex_grow(1.0).flex_basis(0.0).min_width(0.0));
    Stack::horizontal()
        .children((open, missing_controls(shell, &folder, gone)))
        .children(vec![remove(shell, &folder, gone)])
        .style(|s| {
            s.width_full()
                .height(34.0)
                .gap(6.0)
                .padding_right(8.0)
                .items_center()
                .border_radius(8.0)
                .hover(|s| s.background(theme::hover()))
        })
}

/// What can be done about a project that is not where it was.
fn missing_controls(shell: &Rc<Shell>, folder: &Path, gone: Memo<bool>) -> impl IntoView + use<> {
    let (finds, find) = (shell.clone(), folder.to_path_buf());
    let (forgets, forgotten) = (shell.clone(), folder.to_path_buf());
    Stack::horizontal()
        .children((
            Label::new("Not found").style(|s| s.color(theme::warning().text).font_size(12.0)),
            button(None, || "Locate…".into(), Emphasis::Plain, || true, move || finds.locate(&find)),
            button(None, || "Remove".into(), Emphasis::Quiet, || true, move || forgets.forget(&forgotten)),
        ))
        .style(move |s| s.gap(6.0).items_center().flex_shrink(0.0).apply_if(!gone.get(), |s| s.hide()))
}

fn remove(shell: &Rc<Shell>, folder: &Path, gone: Memo<bool>) -> AnyView {
    let (shell, folder) = (shell.clone(), folder.to_path_buf());
    let button = icon_button(icon::X, "Remove from recent. The folder stays.", move || shell.forget(&folder));
    Stack::new().children(button).style(move |s| s.flex_shrink(0.0).apply_if(gone.get(), |s| s.hide())).into_any()
}

// A new paper

pub struct NewPaper {
    name: RwSignal<String>,
    location: RwSignal<PathBuf>,
    language: RwSignal<Kind>,
    trouble: RwSignal<Option<String>>,
}

impl NewPaper {
    /// Make the paper once what is open may be left, and open it to be written.
    fn create(&self, shell: &Rc<Shell>) {
        let (location, name) = (self.location.get_untracked(), self.name.get_untracked().trim().to_owned());
        let said = arrange::check_name(&name).map_err(|error| error.to_string()).and_then(|()| {
            let is_taken = location.join(&name).symlink_metadata().is_ok();
            let reason = || format!("There is something called {name} in this folder already. Choose another name.");
            if is_taken { Err(reason()) } else { Ok(()) }
        });
        if let Err(reason) = said {
            return self.trouble.set(Some(reason));
        }
        shell.close_over();
        let language = self.language.get_untracked();
        shell.leave_then(move |shell| match arrange::new_paper(&location, &name, language) {
            Ok(paper) => {
                shell.projects.set_place_for_papers(&location);
                shell.projects.set_language_for_papers(language);
                let folder = paper.parent().unwrap_or(&location).to_path_buf();
                shell.arrive(&folder, Wanted { main: Some(paper), is_new: true, ..Wanted::default() });
            }
            Err(error) => shell.trouble.set(Some(error.to_string())),
        });
    }
}

pub fn form(shell: &Rc<Shell>, form: &Rc<NewPaper>) -> impl IntoView + use<> {
    let (name, location, language, trouble) = (form.name, form.location, form.language, form.trouble);
    Effect::new(move |_| {
        name.track();
        location.track();
        trouble.set(None);
    });
    let (entered, entered_in) = (form.clone(), shell.clone());
    let input = TextInput::new_rw(name);
    let first = input.id();
    Timer::next_frame(move || first.request_focus());
    let input = input
        .placeholder("On compact sets")
        .on_enter(move |_| entered.create(&entered_in))
        .accessible_label("Name of the paper")
        .style(|s| {
            s.width_full()
                .height(32.0)
                .padding_horiz(10.0)
                .items_center()
                .font_size(14.0)
                .border_radius(7.0)
                .background(theme::base())
                .ring(theme::border())
                .color(theme::text())
                .keyboard_navigable()
                .focus(|s| s.border_color(theme::focus()))
                .class(PlaceholderTextClass, |s| s.color(theme::subtle()))
        });
    let elsewhere = {
        let shell = shell.clone();
        move || {
            let mut dialog = FileDialog::new().title("Where to put the paper").select_directories();
            let now = location.get_untracked();
            if now.is_dir() {
                dialog = dialog.force_starting_directory(now);
            }
            choose(dialog, &shell, move |_, path| location.set(path.to_path_buf()));
        }
    };
    let (elsewhere, second) = stop_button("Choose…".into(), Emphasis::Plain, elsewhere);
    let place = Stack::horizontal()
        .children((
            icon(icon::FOLDER, 15.0, theme::muted),
            text(move || location.with(|location| shortened(location, 46))).style(|s| s.min_width(0.0).text_ellipsis()),
            spacer(),
            elsewhere,
        ))
        .style(|s| s.width_full().gap(8.0).items_center());
    let result = text(move || {
        let name = name.with(|name| name.trim().to_owned());
        let file = if language.get() == Kind::Typst { "main.typ" } else { "main.tex" };
        match trouble.get() {
            Some(trouble) => trouble,
            None if name.is_empty() => format!("A folder of this name is created there, with {file} in it."),
            None => format!("Creates the folder {name} there, with {file} in it."),
        }
    })
    .style(move |s| {
        s.color(if trouble.with(Option::is_some) { theme::danger().text } else { theme::muted() })
            .font_size(12.5)
            .line_height(1.45)
            .min_height(37.0)
            .max_width_full()
            .text_wrap()
    });
    let gives_up = shell.clone();
    let (cancel, third) = stop_button("Cancel".into(), Emphasis::Plain, move || gives_up.close_over());
    let (made, made_in) = (form.clone(), shell.clone());
    let (create, fourth) = stop_button("Create paper".into(), Emphasis::Primary, move || made.create(&made_in));
    let mut stops = vec![first];
    let languages = [(Kind::Tex, "LaTeX"), (Kind::Typst, "Typst")].map(|(kind, name)| {
        let choice = segment(name, move || language.get() == kind, move || language.set(kind)).into_view();
        stops.push(choice.id());
        choice.into_any()
    });
    stops.extend([second, third, fourth]);
    shell.stops_over.replace(stops);
    let label = |label: &'static str| Label::new(label).style(|s| s.color(theme::muted()).medium().font_size(12.5));
    let field = |name: &'static str, control: AnyView| {
        Stack::vertical().children((label(name), control)).style(|s| s.width_full().gap(6.0))
    };
    let row = Stack::horizontal().children((cancel, create)).style(|s| s.width_full().justify_end().gap(8.0));
    let views = vec![
        Label::new("New paper").style(|s| s.semibold().font_size(15.0)).into_any(),
        field("Name", input.into_any()).into_any(),
        field("Written in", Stack::horizontal().children((segment_row(languages.into()),)).into_any()).into_any(),
        field("Location", place.into_any()).into_any(),
        result.into_any(),
        row.into_any(),
    ];
    sheet(views, 480.0)
        .accessible_role(floem::accesskit::Role::Dialog)
        .accessible_label("New paper")
        .style(|s| s.padding(20.0).gap(14.0))
}

// Without a main document

/// Said in the place of the tabs while nothing is open.
pub fn no_main(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let (vanished, candidates) = (shell.vanished, shell.candidates);
    let shell = shell.clone();
    let page = Stack::vertical()
        .children(move || {
            let (vanished, candidates) = (vanished.get(), candidates.get());
            let shell = shell.clone();
            vec![Effect::untrack(move || {
                if let Some(vanished) = vanished {
                    gone(&shell, &vanished).into_any()
                } else if !candidates.is_empty() {
                    several(&shell, &candidates).into_any()
                } else {
                    none(&shell).into_any()
                }
            })]
        })
        .style(|s| s.width_full().min_height_full().items_center().justify_center().flex_shrink(0.0).padding(24.0));
    quiet_scroll(Scroll::new(page)).style(|s| s.size_full())
}

fn heading(title: String, about: String) -> impl IntoView {
    Stack::vertical()
        .children((
            Label::new(title).style(|s| s.semibold().font_size(16.0).line_height(1.35).text_wrap().max_width_full()),
            Label::new(about).style(|s| s.color(theme::muted()).line_height(1.5).text_wrap().max_width_full()),
        ))
        .style(|s| s.width_full().gap(6.0))
}

fn column(views: Vec<AnyView>) -> impl IntoView {
    Stack::vertical().children(views).style(|s| s.width(420.0).max_width_full().gap(16.0).flex_shrink(0.0))
}

fn buttons(views: Vec<AnyView>) -> AnyView {
    Stack::horizontal().children(views).style(|s| s.gap(8.0)).into_any()
}

fn choose_main(shell: &Rc<Shell>, emphasis: Emphasis) -> AnyView {
    let shell = shell.clone();
    let label = || "Choose the main document…".into();
    button(None, label, emphasis, || true, move || shell.find_file(Purpose::Main)).into_any()
}

fn gone(shell: &Rc<Shell>, path: &Path) -> impl IntoView + use<> {
    let name = shell.sources.name(path);
    let about = "This project's paper was built from it. If it has another name now, choose it. The other files can be \
                 opened from the list.";
    let choose = choose_main(shell, Emphasis::Primary);
    column(vec![heading(format!("{name} is no longer here"), about.into()).into_any(), buttons(vec![choose])])
}

fn several(shell: &Rc<Shell>, candidates: &[PathBuf]) -> impl IntoView + use<> {
    let rows = candidates.iter().map(|path| {
        let (name, path, shell) = (shell.sources.name(path), path.clone(), shell.clone());
        press_button()
            .children((
                explorer::kind_icon(&name, Kind::of(&path)),
                Label::new(name.clone()).style(|s| s.medium().min_width(0.0).text_ellipsis()),
            ))
            .on_click(move |_| shell.set_main(&path))
            .accessible_label(name)
            .style(|s| {
                s.width_full()
                    .height(36.0)
                    .gap(9.0)
                    .padding_horiz(10.0)
                    .items_center()
                    .border_radius(8.0)
                    .hover(|s| s.background(theme::hover()))
                    .focus_ring()
            })
            .into_any()
    });
    let rows = Stack::vertical()
        .children(rows.collect::<Vec<_>>())
        .style(|s| s.width_full().padding(4.0).gap(1.0).border_radius(10.0).ring(theme::border()));
    let about =
        "Each of these is a document of its own. The others can still be opened, and you can change this later.";
    let candidates = shell.candidates;
    let browse = button(None, || "Keep browsing".into(), Emphasis::Quiet, || true, move || candidates.set(Vec::new()));
    let title = "Which file is the paper built from?";
    column(vec![heading(title.into(), about.into()).into_any(), rows.into_any(), buttons(vec![browse.into_any()])])
}

fn none(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let new = {
        let shell = shell.clone();
        button(Some(icon::FILE_PLUS), || "New file".into(), Emphasis::Plain, || true, move || shell.new_file())
    };
    let about = "Open a file from the list, or make a new one. To see pages, choose the document they are built from.";
    let choose = choose_main(shell, Emphasis::Plain);
    column(vec![heading("Nothing is open".into(), about.into()).into_any(), buttons(vec![new.into_any(), choose])])
}

/// Said above the tabs while something else is in front.
pub fn no_main_strip(shell: &Rc<Shell>) -> impl IntoView + use<> {
    let vanished = shell.vanished;
    let (named, chooses, shown) = (shell.clone(), shell.clone(), shell.clone());
    let choose = button(
        None,
        || "Choose another…".into(),
        Emphasis::Plain,
        || true,
        move || {
            chooses.find_file(Purpose::Main);
        },
    );
    Stack::horizontal()
        .children((
            text(move || match vanished.get() {
                Some(path) => format!("The main document, {}, is no longer here.", named.sources.name(&path)),
                None => String::new(),
            })
            .style(|s| s.min_width(0.0).text_ellipsis()),
            spacer(),
            choose,
        ))
        .style(move |s| {
            let tone = theme::warning();
            s.width_full()
                .height(theme::PANE_HEADER)
                .flex_shrink(0.0)
                .gap(10.0)
                .padding_left(14.0)
                .padding_right(6.0)
                .items_center()
                .color(tone.text)
                .background(tone.plane)
                .border(1.0)
                .border_color(tone.border)
                .border_radius(12.0)
                .apply_if(!shown.misses_main(), |s| s.hide())
        })
}
