//! The window. It shows the model and passes on presses, and nothing else.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod notify;
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod ui {
    slint::include_modules!();
}
use proven_link::{open, Author, Effort, Message, Mode, Note, OpenError, Sender, Status, Team};
use proven_window::changes::{self, Sign};
use proven_window::files;
use proven_window::list::{lines, order, Line};
use proven_window::markdown::{blocks, web, Block};
use proven_window::model::{short_folder, summary, Alert, Chat, Item, Model, USUAL};
use proven_window::notes::Notes;
use proven_window::prefs::{Appearance, Prefs, Theme, View};
use proven_window::usage;
use slint::winit_030::{winit, winit::event::WindowEvent, EventResult, WinitWindowAccessor};
use slint::{
    CloseRequestResponse, ComponentHandle, Model as _, ModelRc, SharedString, StyledText, Timer, VecModel,
};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use ui::{Changed, Choice, Entry, Kind, Main, Row, Shared, Used};

/// The least time between two drawings while a reply arrives.
const FRAME: Duration = Duration::from_millis(33);

/// The names that `claude` knows its models by, what the person sees, and what each is for.
const MODELS: [(&str, &str, &str); 5] = [
    (USUAL, "Default model", "What your account or settings choose"),
    ("opus", "Opus", "For most coding and longer work"),
    ("sonnet", "Sonnet", "For lighter tasks with a clear goal"),
    ("haiku", "Haiku", "Fast, for simple tasks"),
    ("fable", "Fable", "For the hardest and longest tasks"),
];

/// How much Claude thinks before it answers, and what the person sees.
const EFFORTS: [(Effort, &str); 5] = [
    (Effort::Low, "Low"),
    (Effort::Medium, "Medium"),
    (Effort::High, "High"),
    (Effort::Xhigh, "Extra high"),
    (Effort::Max, "Max"),
];

/// The modes in the order of the menu, what the person sees, and what each does.
const MODES: [(Mode, &str, &str, &str); 3] = [
    (Mode::Ask, "ask", "Manual", "Asks before it changes files or runs commands"),
    (Mode::Edits, "edits", "Accept edits", "Changes and deletes files without asking"),
    (Mode::Plan, "plan", "Plan", "Looks around and makes a plan first"),
];

enum News {
    Connected(Sender, u32),
    Lost(String),
    Message(Message),
}

/// What a row says about another chat: its title, and what it does now.
type Other = Option<(String, &'static str)>;

/// The rows on the screen, and which item each came from, so that only what changed is made again.
#[derive(Default)]
struct Shown {
    chat: Option<u64>,
    version: u64,
    given_back: u64,
    view: View,
    /// For each item: a copy to compare with, what it says about another chat, and how many rows it has.
    items: Vec<(Item, Other, usize)>,
}

/// The files in one folder, to choose from after "@".
#[derive(Default)]
struct Names {
    folder: String,
    all: Vec<String>,
    /// When they were looked up, or when that began.
    since: Option<Instant>,
    looking: bool,
    /// What is in the message box, and where the cursor is.
    text: String,
    cursor: usize,
}

struct App {
    /// Tells the open windows apart.
    id: u64,
    window: slint::Weak<Main>,
    /// The number in the history of the one chat that this window is for. The main window has all chats.
    only: Option<u64>,
    /// The person closed it, and something they confirmed is still carried out.
    closed: Cell<bool>,
    model: RefCell<Model>,
    prefs: RefCell<Prefs>,
    sender: RefCell<Option<Sender>>,
    news: Receiver<News>,
    /// News is waiting, and somebody has been told.
    told: Arc<AtomicBool>,
    rows: Rc<VecModel<Row>>,
    shown: RefCell<Shown>,
    link: RefCell<String>,
    /// Which version of the written note is in its box.
    note_box: Cell<u64>,
    frame: Timer,
    settle: Timer,
    end: Timer,
    names: RefCell<Names>,
    /// The file that the page with changes shows, and what its lines were made from.
    file: RefCell<String>,
    lines_of: RefCell<(u64, Option<changes::Changed>)>,
    /// The person is at the end of the conversation and wants to stay there.
    follow: Cell<bool>,
    drawn: Cell<Instant>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    open_window(Model::default(), None)?;
    // It ends when the last window is closed.
    let done = slint::run_event_loop().map_err(|e| e.to_string());
    for (_, app) in OPEN.take() {
        app.finish();
        app.sender.take(); // Says goodbye. Threads carry on.
    }
    done
}

thread_local! {
    /// The open windows, for the thread that draws.
    static OPEN: RefCell<Vec<(Main, Rc<App>)>> = const { RefCell::new(vec![]) };
    static LAST: Cell<u64> = const { Cell::new(0) };
}

fn windows() -> Vec<Rc<App>> {
    OPEN.with_borrow(|all| all.iter().map(|(_, app)| Rc::clone(app)).collect())
}

fn window(id: u64) -> Option<Rc<App>> {
    windows().into_iter().find(|a| a.id == id)
}

/// Opens the main window, or one for the only chat in `model`. Each has its own connection.
fn open_window(model: Model, only: Option<u64>) -> Result<(), String> {
    let window = Main::new().map_err(|e| format!("The window could not be opened: {e}"))?;
    let (news, incoming) = channel();
    let told = Arc::new(AtomicBool::new(false));
    let id = LAST.get() + 1;
    LAST.set(id);
    let app = Rc::new(App {
        id,
        window: window.as_weak(),
        only,
        closed: Cell::default(),
        model: RefCell::new(model),
        prefs: RefCell::new(
            proven_link::home().map(|h| Prefs::load(&h).unwrap_or_default()).unwrap_or_default(),
        ),
        sender: RefCell::default(),
        news: incoming,
        told: Arc::clone(&told),
        rows: Rc::default(),
        shown: RefCell::default(),
        link: RefCell::default(),
        note_box: Cell::default(),
        frame: Timer::default(),
        settle: Timer::default(),
        end: Timer::default(),
        names: RefCell::default(),
        file: RefCell::default(),
        lines_of: RefCell::default(),
        follow: Cell::new(true),
        drawn: Cell::new(Instant::now()),
    });
    window.set_solo(only.is_some());
    window.set_rows(ModelRc::from(app.rows.clone()));
    if !cfg!(windows) {
        window.global::<ui::Look>().set_mono("DejaVu Sans Mono".into());
    }
    app.model.borrow_mut().modes = app.prefs.borrow().modes.clone();
    if only.is_none() {
        app.model.borrow_mut().new_chat(Instant::now());
    }
    connect_presses(&window, &app);
    app.refresh();
    let tell = move |n: News| {
        if news.send(n).is_err() {
            return false;
        }
        told.swap(true, Ordering::AcqRel) || slint::invoke_from_event_loop(move || window_hears(id)).is_ok()
    };
    std::thread::Builder::new()
        .name("link".into())
        .spawn(move || listen(&tell))
        .map_err(|e| e.to_string())?;
    window.show().map_err(|e| e.to_string())?;
    window.invoke_focus_box();
    OPEN.with_borrow_mut(|all| all.push((window, app)));
    Ok(())
}

fn window_hears(id: u64) {
    if let Some(app) = window(id) {
        app.hear();
    }
}

/// Keeps a connection to the background process, for as long as anyone wants to hear about it.
fn listen(tell: &dyn Fn(News) -> bool) {
    let mut pause = Duration::from_millis(200);
    loop {
        let problem = match connect() {
            Ok((sender, mut receiver)) => {
                pause = Duration::from_millis(200);
                if !tell(News::Connected(sender, receiver.process)) {
                    return;
                }
                loop {
                    match receiver.receive() {
                        Ok(Some(m)) => {
                            if !tell(News::Message(m)) {
                                return;
                            }
                        }
                        Ok(None) => break "The background process has ended. Connecting again.".into(),
                        Err(e) => break format!("The background process cannot be understood: {e}"),
                    }
                }
            }
            Err(e) => e,
        };
        if !tell(News::Lost(problem)) {
            return;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_secs(30));
    }
}

fn connect() -> Result<(Sender, proven_link::Receiver), String> {
    let home = proven_link::home().ok_or("There is no folder for this app's own files.")?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let engine = me.with_file_name(format!("proven-engine{}", std::env::consts::EXE_SUFFIX));
    open(&home, &engine).map_err(|e| match e {
        OpenError::OtherVersion(_) => {
            "Another version of this app is still running chats. End them there, and this window will connect.".into()
        }
        OpenError::Failed(e) => format!("The background process could not be started: {e}"),
    })
}

fn connect_presses(w: &Main, app: &Rc<App>) {
    /// Changes the model and shows the result.
    fn on(app: &Rc<App>, f: impl Fn(&mut Model) + 'static) -> impl Fn() + 'static {
        let app = Rc::clone(app);
        move || {
            f(&mut app.model.borrow_mut());
            app.refresh();
        }
    }
    /// Does something with the note that has this number on the page.
    fn on_note(app: &Rc<App>, f: impl Fn(&mut Notes, u64, Instant) + 'static) -> impl Fn(SharedString) {
        let app = Rc::clone(app);
        move |note| {
            if let Ok(note) = note.parse() {
                app.model.borrow_mut().on_notes(|n| f(n, note, Instant::now()));
            }
            app.refresh();
        }
    }
    let a = Rc::downgrade(app);
    w.window().on_close_requested(move || {
        if let Some(a) = a.upgrade() {
            a.close();
        }
        CloseRequestResponse::HideWindow
    });
    let a = Rc::clone(app);
    w.on_open_window(move |id| {
        if let Ok(id) = id.parse() {
            a.open_own(id);
        }
    });
    w.on_new_chat(on(app, |m| m.new_chat(Instant::now())));
    w.on_new_project(on(app, |m| m.new_project(Instant::now())));
    w.on_interrupt(on(app, Model::interrupt));
    w.on_stop_everything(on(app, Model::stop_everything));
    w.on_resume(on(app, |m| m.resume(Instant::now())));
    w.on_uncovered(on(app, |m| m.uncovered(Instant::now())));
    w.on_trust(on(app, |m| m.trust(Instant::now())));
    w.on_do_not_trust(on(app, Model::do_not_trust));
    w.on_ask_delete(on(app, |m| m.ask_delete(Instant::now())));
    w.on_keep(on(app, Model::keep));
    w.on_delete(on(app, |m| m.delete(Instant::now())));
    let a = Rc::clone(app);
    w.on_rename(move |t| {
        a.model.borrow_mut().rename(&t);
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_search(move |t| {
        a.model.borrow_mut().search(&t);
        a.refresh();
    });
    w.on_open_notes(on(app, |m| m.open_notes(Instant::now())));
    w.on_open_waiting_notes(on(app, |m| m.open_waiting(Instant::now())));
    w.on_try_notes(on(app, |m| m.on_notes(Notes::ask)));
    w.on_close_notes(on(app, |m| m.close_notes(Instant::now())));
    w.on_keep_note(on(app, |m| m.on_notes(|n| n.keep(Instant::now()))));
    w.on_remove_note(on(app, |m| m.on_notes(|n| n.remove(Instant::now()))));
    w.on_cancel_note(on(app, |m| m.on_notes(|n| n.cancel(Instant::now()))));
    w.on_save_note(on(app, |m| m.on_notes(|n| n.save(Instant::now()))));
    let a = Rc::clone(app);
    w.on_note_typed(move |t| a.model.borrow_mut().notes.typed(&t));
    w.on_approve_note(on_note(app, |n, note, now| n.approve(note, now)));
    w.on_later_note(on_note(app, |n, note, now| n.later(note, now)));
    w.on_ask_remove_note(on_note(app, |n, note, now| n.ask_remove(note, now)));
    let a = Rc::clone(app);
    w.on_write_note(move |note| {
        a.model.borrow_mut().on_notes(|n| n.write(note.parse().ok(), Instant::now()));
        a.refresh();
    });
    w.on_close_problem(on(app, |m| m.problem = None));
    let a = Rc::clone(app);
    w.on_pick(move |id| {
        let now = Instant::now();
        // One that was found goes by its number in the chat history.
        match id.strip_prefix("saved/").map(str::parse) {
            Some(Ok(saved)) => a.model.borrow_mut().open(saved, now),
            Some(Err(_)) => {}
            None => {
                if let Ok(id) = id.parse() {
                    a.model.borrow_mut().select(id, now);
                }
            }
        }
        a.follow.set(true);
        a.refresh();
        a.to_end();
    });
    let a = Rc::clone(app);
    w.on_step(move |by| {
        let list = order(&a.model.borrow().chats, &a.prefs.borrow());
        a.model.borrow_mut().step(by, &list, Instant::now());
        a.follow.set(true);
        a.refresh();
        a.to_end();
    });
    let a = Rc::clone(app);
    w.on_set_folder(move |f| {
        let id = a.model.borrow().selected;
        if let Some(id) = id {
            a.model.borrow_mut().folder(id, &f);
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_set_model(move |name| {
        // One menu has both.
        match name.strip_prefix("effort/") {
            Some(e) => a.model.borrow_mut().choose_effort(Effort::read(e)),
            None => a.model.borrow_mut().choose_model(&name),
        }
        a.refresh();
    });
    w.on_look_at_usage(on(app, |_| {}));
    let a = Rc::clone(app);
    w.on_set_mode(move |id| {
        if let Some((mode, ..)) = MODES.iter().find(|m| m.1 == id.as_str()) {
            a.model.borrow_mut().choose_mode(*mode);
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_pin(move |id, on| {
        let saved =
            a.model.borrow().chats.iter().find(|c| c.id.to_string() == id.as_str()).and_then(|c| c.saved);
        if let Some(saved) = saved {
            a.prefer(|p| p.pin(saved, on));
        }
    });
    let a = Rc::clone(app);
    w.on_pick_some(on(app, |m| m.pick_some(true)));
    w.on_pick_none(on(app, |m| m.pick_some(false)));
    w.on_toggle_pick(move |id| {
        if let Ok(id) = id.parse() {
            a.model.borrow_mut().pick(id);
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_archive(move |id, on| {
        // The picked chats, or this one.
        let ids: Vec<u64> = match &a.model.borrow().picked {
            Some(picked) => picked.iter().copied().collect(),
            None => id.parse().into_iter().collect(),
        };
        let saved: Vec<u64> = if on {
            a.model.borrow_mut().archive(&ids, Instant::now())
        } else {
            a.model.borrow().chats.iter().filter(|c| ids.contains(&c.id)).filter_map(|c| c.saved).collect()
        };
        a.prefer(|p| p.archive(&saved, on));
    });
    let a = Rc::clone(app);
    w.on_put(move |id, section| {
        let saved =
            a.model.borrow().chats.iter().find(|c| c.id.to_string() == id.as_str()).and_then(|c| c.saved);
        if let Some(saved) = saved {
            a.prefer(|p| p.put(saved, section.strip_prefix("in/")));
        }
    });
    let a = Rc::clone(app);
    w.on_rename_section(move |old, new| a.prefer(|p| p.rename_section(&old, &new)));
    let a = Rc::clone(app);
    w.on_remove_section(move |name| a.prefer(|p| p.remove_section(&name)));
    let a = Rc::clone(app);
    w.on_set_show_archived(move |yes| a.prefer(|p| p.show_archived = yes));
    let a = Rc::clone(app);
    w.on_set_quiet(move |yes| a.prefer(|p| p.quiet = yes));
    let a = Rc::clone(app);
    w.on_set_view(move |i| {
        if let Some(view) = View::ALL.get(i as usize) {
            a.model.borrow_mut().close_tools();
            a.prefer(|p| p.view = *view);
        }
    });
    let a = Rc::clone(app);
    w.on_set_by_folder(move |yes| a.prefer(|p| p.by_folder = yes));
    let a = Rc::clone(app);
    w.on_set_narrow(move |yes| a.prefer(|p| p.narrow = yes));
    let a = Rc::clone(app);
    w.on_set_theme(move |i| {
        if let Some(theme) = Theme::ALL.get(i as usize) {
            a.prefer(|p| p.theme = *theme);
        }
    });
    let a = Rc::clone(app);
    w.on_set_appearance(move |i| {
        a.prefer(|p| {
            p.look = match i {
                1 => Appearance::Light,
                2 => Appearance::Dark,
                _ => Appearance::System,
            }
        })
    });
    let a = Rc::clone(app);
    w.on_add_files(move || a.add_files());
    let a = Rc::clone(app);
    w.on_remove_file(move |i| {
        let gone = a.model.borrow_mut().detach(i as usize);
        gone.iter().for_each(|f| forget_picture(f));
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_paste(move || a.paste());
    let a = Rc::clone(app);
    w.on_at_cursor(move |text, cursor| {
        {
            let mut n = a.names.borrow_mut();
            (n.text, n.cursor) = (text.into(), usize::try_from(cursor).unwrap_or_default());
        }
        a.suggest();
    });
    let a = Rc::clone(app);
    w.on_pick_name(move |i| a.pick_name(i as usize));
    let a = Rc::clone(app);
    w.window().on_winit_window_event(move |_, e| {
        if let WindowEvent::DroppedFile(f) = e {
            a.attach(vec![f.clone()]);
        }
        EventResult::Propagate
    });
    let a = Rc::clone(app);
    w.on_browse(move || a.browse());
    let a = Rc::clone(app);
    w.on_send(move |t| {
        let taken = a.model.borrow_mut().say(&t);
        let saved = a.model.borrow().chat().and_then(|c| c.saved);
        if let Some(saved) = saved.filter(|s| taken && a.prefs.borrow().archived.contains(s)) {
            a.prefer(|p| p.archive(&[saved], false));
        }
        a.follow.set(true);
        a.refresh();
        a.to_end();
        // If it could not be sent after all, the words are back in the box and must stay there.
        taken && a.model.borrow().chat().is_some_and(|c| c.draft.is_empty() && c.files.is_empty())
    });
    let a = Rc::clone(app);
    w.on_typed(move |t| a.model.borrow_mut().draft(&t));
    let a = Rc::clone(app);
    w.on_answer(move |card, allow| {
        if let Some((Ok(thread), Ok(card))) = card.split_once('/').map(|(t, c)| (t.parse(), c.parse())) {
            a.model.borrow_mut().answer(thread, card, allow, Instant::now());
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_begin_plan(move |card, edits| {
        if let Some((Ok(thread), Ok(card))) = card.split_once('/').map(|(t, c)| (t.parse(), c.parse())) {
            let then = if edits { Mode::Edits } else { Mode::Ask };
            a.model.borrow_mut().begin_plan(thread, card, then, Instant::now());
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_scrolled(move || {
        a.end.stop();
        a.follow.set(a.window.upgrade().is_some_and(|w| w.invoke_at_end()));
    });
    let a = Rc::clone(app);
    w.on_resized(move || {
        if a.follow.get() {
            a.to_end();
        }
    });
    let a = Rc::clone(app);
    w.on_open_tool(move |i| {
        let item = a.model.borrow().chat().and_then(|c| c.items.get(i as usize).cloned());
        if let Some(Item::Began { chat, .. }) = item {
            return a.go_to(chat);
        }
        let file = match item {
            Some(Item::Tool { change: Some(change), .. }) => Some(change.file),
            _ => None,
        };
        let Some(file) = file else {
            a.model.borrow_mut().open_tool(i as usize);
            return a.refresh();
        };
        *a.file.borrow_mut() = file;
        a.refresh();
        if let Some(w) = a.window.upgrade() {
            w.invoke_open_changes();
        }
    });
    let a = Rc::clone(app);
    w.on_show_file(move |i| {
        let all = a.model.borrow().chat().map(|c| changes::files(&c.items)).unwrap_or_default();
        if let Some(f) = all.into_iter().nth(i as usize) {
            *a.file.borrow_mut() = f.file;
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_ask_link(move |l| {
        if web(&l) {
            *a.link.borrow_mut() = l.into();
        } else {
            a.model.borrow_mut().problem =
                Some("This link is not an ordinary web address, so it is not opened.".into());
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_close_link(move || {
        a.link.borrow_mut().clear();
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_follow_link(move || {
        let link = std::mem::take(&mut *a.link.borrow_mut());
        if web(&link) {
            let mut c = if cfg!(windows) {
                let system =
                    std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
                let mut c = std::process::Command::new(system.join(r"System32\rundll32.exe"));
                c.arg("url.dll,FileProtocolHandler");
                c
            } else {
                std::process::Command::new("xdg-open")
            };
            if let Err(e) = c.arg(&link).spawn() {
                a.model.borrow_mut().problem = Some(format!("The browser could not be opened: {e}"));
            }
        }
        a.refresh();
    });
}

impl App {
    #[cfg(windows)]
    fn browse(self: &Rc<Self>) {
        let app = Rc::clone(self);
        // The person can go to another chat while the dialog is open.
        let Some((id, from)) = self.model.borrow().chat().map(|c| (c.id, c.folder.clone())) else { return };
        let _ = slint::spawn_local(async move {
            if let Some(f) = rfd::AsyncFileDialog::new().set_directory(from).pick_folder().await {
                app.model.borrow_mut().folder(id, &f.path().to_string_lossy());
                app.refresh();
            }
        });
    }
    #[cfg(not(windows))]
    fn browse(&self) {}

    #[cfg(windows)]
    fn add_files(self: &Rc<Self>) {
        let app = Rc::clone(self);
        let Some((id, from)) = self.model.borrow().chat().map(|c| (c.id, c.folder.clone())) else { return };
        let _ = slint::spawn_local(async move {
            if let Some(all) = rfd::AsyncFileDialog::new().set_directory(from).pick_files().await {
                app.attach_to(id, all.iter().map(|f| f.path().to_owned()).collect());
            }
        });
    }
    #[cfg(not(windows))]
    fn add_files(&self) {}

    fn attach(self: &Rc<Self>, files: Vec<PathBuf>) {
        let id = self.model.borrow().selected;
        if let Some(id) = id {
            self.attach_to(id, files);
        }
    }

    fn attach_to(self: &Rc<Self>, id: u64, files: Vec<PathBuf>) {
        let count = files.len();
        let named: Vec<_> = files.into_iter().filter_map(|f| f.into_os_string().into_string().ok()).collect();
        let all = named.len() == count;
        named.iter().filter(|f| !files::may_attach(f)).for_each(|f| forget_picture(f));
        {
            let mut m = self.model.borrow_mut();
            if !(m.attach(id, named) && all) {
                m.problem = Some("Claude cannot read a file with a # or a quotation mark in its name, or in the name of a folder it is in. Move or rename it first.".into());
            }
        }
        self.refresh();
        if let Some(w) = self.window.upgrade() {
            w.invoke_focus_box();
        }
    }

    /// Takes files or a picture from the clipboard.
    fn paste(self: &Rc<Self>) -> bool {
        let Ok(mut c) = arboard::Clipboard::new() else { return false };
        if let Ok(files) = c.get().file_list() {
            if !files.is_empty() {
                self.attach(files);
                return true;
            }
        }
        // Programs often put a picture of the text next to the text.
        if c.get_text().is_ok_and(|t| !t.is_empty()) {
            return false;
        }
        let Ok(picture) = c.get_image() else { return false };
        match keep_picture(&picture) {
            Ok(file) => self.attach(vec![file]),
            Err(e) => {
                self.model.borrow_mut().problem = Some(format!("The picture could not be saved: {e}"));
                self.refresh();
            }
        }
        true
    }

    /// Shows the files that fit what the person types after "@".
    fn suggest(self: &Rc<Self>) {
        let Some(w) = self.window.upgrade() else { return };
        let folder = self.model.borrow().chat().map(|c| c.folder.trim().to_owned()).unwrap_or_default();
        let mut n = self.names.borrow_mut();
        let Some((_, word)) = files::asked(&n.text, n.cursor).filter(|_| !folder.is_empty()) else {
            drop(n);
            return self.show_names(&w, vec![]);
        };
        let known = n.folder == folder;
        let fit = if known { files::fitting(&n.all, word, 8) } else { vec![] };
        let fit: Vec<SharedString> = fit.into_iter().map(SharedString::from).collect();
        let old = n.since.is_none_or(|t| t.elapsed() > Duration::from_secs(10));
        if !n.looking && (!known || old) {
            n.looking = true;
            let id = self.id;
            std::thread::spawn(move || {
                let all = files::names(Path::new(&folder));
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(app) = window(id) else { return };
                    {
                        let mut n = app.names.borrow_mut();
                        (n.folder, n.all, n.since, n.looking) = (folder, all, Some(Instant::now()), false);
                    }
                    app.suggest();
                });
            });
        }
        drop(n);
        self.show_names(&w, fit);
    }

    /// The files that Claude changed in this chat, and the lines of one of them.
    fn show_changes(&self, w: &Main, c: &Chat) {
        let all = changes::files(&c.items);
        let (added, removed) =
            all.iter().fold((0_u64, 0_u64), |(a, r), f| (a + u64::from(f.added), r + u64::from(f.removed)));
        w.set_earlier(matches!(c.items.first(), Some(Item::Earlier(_))));
        w.set_changed_lines(format!("+{added} \u{2212}{removed}").into());
        let shown = all.iter().map(|f| {
            let (name, place) = changes::place(&f.file, &c.folder);
            let (added, removed) = (format!("+{}", f.added).into(), format!("\u{2212}{}", f.removed).into());
            Changed { name: name.into(), place: place.into(), added, removed }
        });
        same_or_set(&w.get_changed_files(), shown.collect(), |v| w.set_changed_files(v));
        // The first one, unless one of this chat was chosen.
        let at = all.iter().position(|f| f.file == *self.file.borrow()).unwrap_or(0);
        w.set_file_shown(at as i32);
        // It stays on the page when others come before it.
        if let Some(f) = all.get(at).filter(|_| w.get_page() == "changes") {
            self.file.borrow_mut().clone_from(&f.file);
        }
        let now = (c.id, all.get(at).cloned());
        if *self.lines_of.borrow() == now {
            return;
        }
        let number = |n: u32| if n == 0 { SharedString::new() } else { n.to_string().into() };
        let lines = now.1.iter().flat_map(|f| changes::lines(&c.items, &f.file)).map(|l| ui::Line {
            sign: match l.sign {
                Sign::Same => ui::Sign::Same,
                Sign::Added => ui::Sign::Added,
                Sign::Removed => ui::Sign::Removed,
                Sign::About => ui::Sign::About,
            },
            old: number(l.old),
            new: number(l.new),
            text: l.text.replace('\t', "    ").into(),
        });
        w.set_file_lines(Rc::new(VecModel::from_iter(lines)).into());
        *self.lines_of.borrow_mut() = now;
    }

    fn show_names(self: &Rc<Self>, w: &Main, names: Vec<SharedString>) {
        // They were in front of a request, which has only just come up again.
        if names.is_empty() && w.get_names().row_count() > 0 {
            self.model.borrow_mut().uncovered(Instant::now());
            w.set_names(ModelRc::default());
            return self.refresh();
        }
        same_or_set(&w.get_names(), names, |v| w.set_names(v));
    }

    fn pick_name(self: &Rc<Self>, i: usize) {
        let Some(w) = self.window.upgrade() else { return };
        let Some(file) = w.get_names().row_data(i) else { return };
        let new = {
            let n = self.names.borrow();
            files::put(&n.text, n.cursor, &file)
        };
        if let Some((text, cursor)) = new {
            self.model.borrow_mut().draft(&text);
            w.set_draft(text.into());
            w.invoke_cursor_to(cursor as i32);
        }
    }

    /// Changes how the window is, and keeps that for the next time.
    fn prefer(self: &Rc<Self>, f: impl Fn(&mut Prefs)) {
        let home = proven_link::home().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound));
        match home.and_then(|h| Prefs::change(&h, &f)) {
            Ok(p) => {
                // The other windows look the same.
                for a in windows().into_iter().filter(|a| a.id != self.id && !a.closed.get()) {
                    a.model.borrow_mut().modes.clone_from(&p.modes);
                    a.prefs.borrow_mut().clone_from(&p);
                    a.refresh();
                }
                *self.prefs.borrow_mut() = p;
            }
            Err(e) => {
                f(&mut self.prefs.borrow_mut());
                self.model.borrow_mut().problem =
                    Some(format!("Your choice could not be saved for the next time: {e}"));
            }
        }
        self.refresh();
    }

    /// Opens this chat in a window of its own, or brings that window to the front.
    fn open_own(self: &Rc<Self>, id: u64) {
        let saved = self.model.borrow().chats.iter().find(|c| c.id == id).and_then(|c| c.saved);
        let Some(saved) = saved else { return };
        if let Some(a) = windows().into_iter().find(|a| a.only == Some(saved) && !a.closed.get()) {
            return a.to_front();
        }
        let Some(model) = self.model.borrow().alone(id, Instant::now()) else { return };
        if let Err(e) = open_window(model, Some(saved)) {
            self.model.borrow_mut().problem = Some(e);
            self.refresh();
        }
    }

    /// Shows a saved chat: in this window if it has all chats, or else where that can be.
    fn go_to(self: &Rc<Self>, saved: u64) {
        let all = windows();
        let mut open = all.iter().filter(|a| !a.closed.get());
        let to = if self.only.is_none() { Some(self) } else { open.clone().find(|a| a.only.is_none()) };
        if let Some(a) = to {
            if a.id != self.id {
                a.to_front();
            }
            if let Some(w) = a.window.upgrade() {
                w.invoke_show_chat(format!("saved/{saved}").into());
            }
        } else if let Some(a) = open.find(|a| a.only == Some(saved)) {
            a.to_front();
        } else {
            let id = self.model.borrow().chats.iter().find(|c| c.saved == Some(saved)).map(|c| c.id);
            id.into_iter().for_each(|id| self.open_own(id));
        }
    }

    fn to_front(&self) {
        let Some(w) = self.window.upgrade() else { return };
        w.window().with_winit_window(|w| {
            w.set_minimized(false);
            w.focus_window();
        });
    }

    fn has_focus(&self) -> bool {
        self.window.upgrade().and_then(|w| w.window().with_winit_window(|w| w.has_focus())) == Some(true)
    }

    /// The person closed the window. Others may still be open.
    fn close(&self) {
        self.closed.set(true);
        self.forget_unsent();
        self.model.borrow_mut().start_nothing();
        self.post();
        let id = self.id;
        // Not while the window itself is telling about it.
        Timer::single_shot(Duration::ZERO, move || window(id).iter().for_each(|a| a.leave()));
    }

    /// Lets go of a closed window, once nothing that the person confirmed is under way.
    fn leave(&self) {
        // The last one is left to `finish`, which waits.
        let others = windows().iter().any(|a| !a.closed.get());
        if others && !(self.sender.borrow().is_some() && self.model.borrow().busy_deleting()) {
            self.sender.take();
            let gone = OPEN.with_borrow_mut(|all| {
                all.iter().position(|(_, a)| a.id == self.id).map(|at| all.remove(at))
            });
            drop(gone);
        }
    }

    /// Deletes pictures that were pasted and never sent.
    fn forget_unsent(&self) {
        let m = self.model.borrow();
        m.chats.iter().flat_map(Chat::unsent).chain(m.forgotten.clone()).for_each(|f| forget_picture(&f));
    }

    /// The windows are gone. What the person confirmed is still carried out.
    fn finish(&self) {
        self.forget_unsent();
        let mut until = Instant::now() + Duration::from_secs(10);
        self.post();
        while self.sender.borrow().is_some() && self.model.borrow().busy_deleting() {
            match self.news.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(News::Message(m)) => {
                    let mut model = self.model.borrow_mut();
                    model.receive(m, Instant::now());
                    model.start_nothing();
                    // It still answers.
                    until = Instant::now() + Duration::from_secs(10);
                }
                _ => return,
            }
            self.forget_notifications();
            self.post();
        }
    }

    /// The title of a deleted chat may not stay in the notifications.
    fn forget_notifications(&self) {
        for (id, saved) in std::mem::take(&mut self.model.borrow_mut().deleted) {
            // It can have been shown before the chat was saved.
            for tag in [tag(id, None), tag(id, saved)] {
                let _ = notify::forget(&tag);
            }
        }
    }

    /// Takes in all news that has arrived.
    fn hear(self: &Rc<Self>) {
        self.told.store(false, Ordering::Release);
        let now = Instant::now();
        {
            let mut m = self.model.borrow_mut();
            for n in self.news.try_iter() {
                match n {
                    News::Connected(s, process) => {
                        *self.sender.borrow_mut() = Some(s);
                        m.connect(process);
                        m.problem = None;
                    }
                    News::Lost(why) => {
                        self.sender.take();
                        m.disconnect();
                        m.problem = Some(why);
                    }
                    News::Message(message) => m.receive(message, now),
                }
            }
        }
        if self.closed.get() {
            self.model.borrow_mut().start_nothing();
            self.forget_notifications();
            self.post();
            return self.leave();
        }
        self.post();
        // Words that come back must be in the box before the next key is typed into it.
        let waits = {
            let (m, s) = (self.model.borrow(), self.shown.borrow());
            m.chat().is_some_and(|c| s.chat == Some(c.id) && s.given_back != c.given_back)
        };
        if waits {
            self.frame.stop();
            self.refresh();
        } else if !self.frame.running() {
            // Text can arrive much faster than anyone can read it.
            let app = Rc::downgrade(self);
            let wait = FRAME.saturating_sub(self.drawn.get().elapsed());
            self.frame.start(slint::TimerMode::SingleShot, wait, move || refresh(&app));
        }
    }

    /// Sends what the model asked for.
    fn post(&self) {
        let out = std::mem::take(&mut self.model.borrow_mut().out);
        for (request, why) in out {
            let sent = self.sender.borrow().as_ref().map(|s| s.send(request));
            let mut m = self.model.borrow_mut();
            match sent {
                Some(Ok(id)) => m.sent(id, why),
                // The connection is gone. The reader notices that too.
                _ => m.unsent(why),
            }
        }
    }

    fn refresh(self: &Rc<Self>) {
        if self.closed.get() {
            return;
        }
        self.post();
        let forgotten = std::mem::take(&mut self.model.borrow_mut().forgotten);
        forgotten.iter().for_each(|f| forget_picture(f));
        let modes = std::mem::take(&mut self.model.borrow_mut().keep_modes);
        if !modes.is_empty() {
            return self.prefer(|p| p.modes.extend(modes.iter().cloned()));
        }
        self.drawn.set(Instant::now());
        let Some(w) = self.window.upgrade() else { return };
        self.alert(&w);
        let m = self.model.borrow();
        let prefs = self.prefs.borrow();
        let entry = |c: &Chat| Entry {
            id: c.id.to_string().into(),
            title: c.title().into(),
            folder: short_folder(&c.folder).into(),
            status: status(c).into(),
            waiting: c.status == Status::Waiting && c.thread.is_some(),
            working: c.starting
                || (c.thread.is_some() && matches!(c.status, Status::Working | Status::Starting)),
            current: Some(c.id) == m.selected,
            saved: c.saved.is_some(),
            pinned: c.saved.is_some_and(|s| prefs.pins.contains(&s)),
            archived: c.saved.is_some_and(|s| prefs.archived.contains(&s)),
            picked: m.picked.as_ref().is_some_and(|p| p.contains(&c.id)),
            nested: false,
            heading: false,
            own: false,
        };
        let list = lines(&m.chats, &prefs);
        let found = m.found.iter().map(|f| Entry {
            id: format!("saved/{}", f.chat.chat).into(),
            title: f.chat.title.as_str().into(),
            folder: match &f.entry {
                Some((_, around)) => around.split_whitespace().collect::<Vec<_>>().join(" ").into(),
                None => short_folder(&f.chat.folder).into(),
            },
            ..Entry::default()
        });
        // Until something is looked for, the newest chats are there to go to.
        let newest = m.chats.iter().rev().filter(|c| !c.fresh()).take(30).map(entry);
        let results = if m.words.is_empty() { newest.collect() } else { found.collect() };
        same_or_set(&w.get_results(), results, |v| w.set_results(v));
        w.set_results_ready(m.words.is_empty() || m.searched);
        let entries = list.iter().map(|l| match l {
            Line::Heading(h) => Entry { title: (*h).into(), heading: true, ..Entry::default() },
            Line::Section(h) => Entry { title: (*h).into(), heading: true, own: true, ..Entry::default() },
            Line::Chat(c) => entry(c),
            Line::Nested(c) => Entry { nested: true, ..entry(c) },
        });
        same_or_set(&w.get_chats(), entries.collect(), |v| w.set_chats(v));
        w.set_picking(m.picked.is_some());
        w.set_picked(m.picked.as_ref().map_or(0, BTreeSet::len) as i32);
        let sections = prefs.sections.iter().map(|s| Choice {
            id: format!("in/{}", s.name).into(),
            text: s.name.as_str().into(),
            ..Choice::default()
        });
        let none = Choice { id: "in/".into(), text: "No section".into(), ..Choice::default() };
        let sections = sections.chain((!prefs.sections.is_empty()).then_some(none));
        same_or_set(&w.get_sections(), sections.collect(), |v| w.set_sections(v));
        w.set_show_archived(prefs.show_archived);
        w.set_quiet(prefs.quiet);
        w.set_view(View::ALL.iter().position(|v| *v == prefs.view).unwrap_or_default() as i32);
        w.set_by_folder(prefs.by_folder);
        w.set_narrow(prefs.narrow);
        w.set_appearance(match prefs.look {
            Appearance::System => 0,
            Appearance::Light => 1,
            Appearance::Dark => 2,
        });
        w.set_theme(Theme::ALL.iter().position(|t| *t == prefs.theme).unwrap_or_default() as i32);
        w.set_active(m.chats.iter().any(|c| c.thread.is_some() || c.starting));
        w.set_connected(m.connected);
        w.set_stopped(m.stopped);
        let trouble = [&m.problem, &m.trouble].into_iter().flatten().cloned().collect::<Vec<_>>().join("\n");
        w.set_problem(trouble.into());
        w.set_link(self.link.borrow().as_str().into());
        let notes_settle = self.show_notes(&w, &m);
        let Some(c) = m.chat() else { return };
        if self.only.is_some() {
            if c.fresh() {
                // Its chat was deleted or archived, so there is nothing left to show.
                let _ = w.hide();
                drop((m, prefs));
                return self.close();
            }
            w.set_window_title(c.title().into());
        }

        w.set_heading(match m.notes.folder() {
            Some(f) => format!("Shared notes in {}", short_folder(f)).into(),
            None => c.title().into(),
        });
        w.set_has_notes(!c.fresh());
        w.set_chat_notes_waiting(m.notes_waiting.get(&c.folder).map_or(0, |n| *n as i32));
        w.set_status(match status(c) {
            _ if !m.connected => "Connecting".into(),
            // Nothing to say about a chat that waits for the person's next message.
            "Ready" => SharedString::new(),
            s => s.into(),
        });
        w.set_working(matches!(c.status, Status::Working | Status::Waiting) && c.thread.is_some());
        w.set_running(c.thread.is_some());
        w.set_choosing(c.fresh());
        w.set_project(c.team == Team::Main);
        w.set_project_hint(project_hint(m.mode_of(c)).into());
        // The chat that started this one, if it is still there.
        let main = m.chats.iter().find(|o| o.saved.map(Team::StartedBy) == Some(c.team));
        w.set_main_chat(main.map(|m| m.id.to_string()).unwrap_or_default().into());
        w.set_main_title(main.map(Chat::title).unwrap_or_default().into());
        w.set_saved(c.saved.is_some());
        w.set_chat(c.id.to_string().into());
        w.set_nothing_found(m.searched && m.found.is_empty());
        w.set_can_delete(m.connected && c.may_delete());
        w.set_pinned(entry(c).pinned);
        w.set_archived(entry(c).archived);
        w.set_folder(c.folder.trim().into());
        w.set_may_add(cfg!(windows));
        let files = c.files.iter().map(|f| files::label(f).into());
        same_or_set(&w.get_files(), files.collect(), |v| w.set_files(v));
        w.set_folder_name(short_folder(c.folder.trim()).into());
        let known = m.trusted.iter().take(8).map(|f| Choice {
            id: f.into(),
            text: short_folder(f).into(),
            hint: f.into(),
            on: *f == c.folder,
            off: false,
            above: SharedString::new(),
        });
        let browse = cfg!(windows).then(|| Choice {
            id: "browse".into(),
            text: "Open folder".into(),
            ..Choice::default()
        });
        same_or_set(&w.get_folders(), known.chain(browse).collect(), |v| w.set_folders(v));
        // What a chat from an earlier time runs with is not known here.
        let model = c.model.as_deref().or((c.fresh() || c.usual).then_some(USUAL));
        let name = MODELS.iter().find(|(id, ..)| Some(*id) == model).map_or("Model", |(_, name, _)| name);
        let effort = Model::effort_of(c);
        let shown = EFFORTS.iter().find(|(e, _)| Some(*e) == effort);
        w.set_model_name(shown.map_or(name.into(), |(_, e)| format!("{name}, {e}").into()));
        let (may_model, may_effort) = (m.may_choose_model(), m.may_choose_effort());
        w.set_may_model(may_model);
        w.set_may_effort(may_effort);
        let models = MODELS.iter().map(|(id, name, hint)| Choice {
            id: (*id).into(),
            text: (*name).into(),
            hint: (*hint).into(),
            on: Some(*id) == model,
            off: !may_model,
            above: SharedString::new(),
        });
        let level = |id: &str, name: &str, on| Choice {
            id: format!("effort/{id}").into(),
            text: name.into(),
            on,
            off: !may_effort,
            ..Choice::default()
        };
        // Claude cannot be told to go back to its own choice while it runs.
        let usual = c.thread.is_none().then(|| level("", "Usual effort", effort.is_none()));
        let mut levels: Vec<_> = usual
            .into_iter()
            .chain(EFFORTS.iter().map(|(e, name)| level(e.name(), name, Some(*e) == effort)))
            .collect();
        if let Some(first) = levels.first_mut() {
            first.above = "Effort".into();
        }
        same_or_set(&w.get_models(), models.chain(levels).collect(), |v| w.set_models(v));
        let context = c.context.map(|c| Used {
            name: "Conversation".into(),
            part: usage::part(c),
            text: usage::context(c).into(),
        });
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let limits = m.limits.iter().filter_map(|(span, l)| {
            let (name, text) = (usage::name(*span).into(), usage::limit(*l, now)?.into());
            Some(Used { name, part: l.percent as f32 / 100.0, text })
        });
        same_or_set(&w.get_usage(), context.into_iter().chain(limits).collect(), |v| w.set_usage(v));

        let mode = m.mode_of(c);
        let name = MODES.iter().find(|m| m.0 == mode).map_or("", |m| m.2);
        w.set_mode_name(name.into());
        w.set_may_mode(m.may_choose_mode());
        let modes = MODES.iter().map(|(m, id, name, hint)| Choice {
            id: (*id).into(),
            text: (*name).into(),
            hint: (*hint).into(),
            on: *m == mode,
            off: false,
            above: SharedString::new(),
        });
        same_or_set(&w.get_modes(), modes.collect(), |v| w.set_modes(v));

        w.set_asking(c.look.is_some());
        if let Some(l) = &c.look {
            w.set_ask_folder(l.folder.as_str().into());
            w.set_ask_program(l.program.as_str().into());
            let list = l.findings.iter().enumerate();
            let list = list.map(|(i, f)| format!("{}. {}", i + 1, f.replace('\n', "\n    ")));
            w.set_findings(list.collect::<Vec<_>>().join("\n").into());
            w.set_findings_count(l.findings.len() as i32);
            w.set_ask(format!("{}/{}", c.id, l.seen).into());
        }

        let now = Instant::now();
        let (may, may_trust) = (m.may_allow(now), m.may_trust(now));
        w.set_may_allow(may);
        w.set_may_trust(may_trust);
        let may_resume = m.may_resume(now);
        let deleting = m.deleting(now);
        w.set_deleting(deleting.is_some());
        w.set_may_delete(deleting == Some(true));
        let titles = m.to_delete();
        w.set_deleting_count(titles.len() as i32);
        w.set_deleting_what(titles.join("\n").into());
        let kept = m.picked.as_ref().map_or(0, |p| p.len().saturating_sub(titles.len()));
        w.set_deleting_kept(kept as i32);
        w.set_may_resume(may_resume);
        if m.connected
            && ((m.stopped && !may_resume)
                || deleting == Some(false)
                || notes_settle
                || (c.look.is_some() && !may_trust)
                || (!c.cards.is_empty() && !may))
        {
            let app = Rc::downgrade(self);
            self.settle
                .start(slint::TimerMode::SingleShot, Duration::from_millis(150), move || refresh(&app));
        }
        w.set_cards(c.cards.len() as i32);
        if let Some(card) = c.cards.first() {
            w.set_card_tool(card.tool.as_str().into());
            w.set_card_plan(card.plan);
            w.set_card_details(match card.details.as_str() {
                "" if card.plan => {
                    "Claude did not say what the plan is. It may have written it above.".into()
                }
                details => details.into(),
            });
            w.set_card(format!("{}/{}", c.thread.unwrap_or_default(), card.card).into());
        }

        let given_back = {
            let s = self.shown.borrow();
            s.chat != Some(c.id) || s.given_back != c.given_back
        };
        self.show_changes(&w, c);
        let changed = self.show(&m, c);
        if given_back {
            w.set_draft(c.draft.as_str().into());
            // Names belong to what was being typed. The box says so again when something is.
            self.names.borrow_mut().text.clear();
        }
        drop(m);
        if given_back {
            self.show_names(&w, vec![]);
        }
        if changed && self.follow.get() {
            self.to_end();
        }
    }

    /// Says outside the window what happened, if the person looks at something else.
    fn alert(&self, w: &Main) {
        self.forget_notifications();
        let alerts = std::mem::take(&mut self.model.borrow_mut().alerts);
        if alerts.is_empty() || self.prefs.borrow().quiet {
            return;
        }
        let all = windows();
        // The main window tells about every chat. Without it, each window tells about its own.
        if self.only.is_some() && all.iter().any(|a| a.only.is_none() && !a.closed.get()) {
            return;
        }
        // It sees that chat now, in the window for it or in the one with the list.
        let seen: Vec<_> = all.iter().filter(|a| a.has_focus()).map(|a| a.only).collect();
        if seen.contains(&None) {
            return;
        }
        let m = self.model.borrow();
        for c in &m.chats {
            if c.saved.is_some_and(|s| seen.contains(&Some(s)))
                || self.only.is_some_and(|o| c.saved != Some(o))
            {
                continue;
            }
            // Only the newest about each chat.
            let Some((_, what)) = alerts.iter().rev().find(|(id, _)| *id == c.id) else { continue };
            let text = match what {
                Alert::Done => "Claude is done.",
                Alert::Stopped => "Claude has stopped.",
                Alert::NeedsYou => "Claude needs your answer.",
            };
            let ask = winit::window::UserAttentionType::Informational;
            w.window().with_winit_window(|w| w.request_user_attention(Some(ask)));
            let (id, here) = (c.id, self.id);
            // Windows may not allow notifications. The sidebar says the same.
            let _ = notify::notify(&tag(id, c.saved), &c.title(), text, move || {
                let _ = slint::invoke_from_event_loop(move || {
                    window(here).iter().for_each(|a| a.come_to(id));
                });
            });
        }
    }

    /// The person pressed a notification about this chat.
    fn come_to(self: &Rc<Self>, id: u64) {
        let saved = match self.model.borrow().chats.iter().find(|c| c.id == id) {
            Some(c) => c.saved,
            None => return self.to_front(),
        };
        // It may have a window of its own.
        if let Some(a) = windows().iter().find(|a| a.only.is_some() && a.only == saved && !a.closed.get()) {
            return a.to_front();
        }
        self.to_front();
        if let Some(w) = self.window.upgrade() {
            w.invoke_show_chat(id.to_string().into());
        }
    }

    /// The page with shared notes. Returns true if its presses have to wait a little.
    fn show_notes(&self, w: &Main, m: &Model) -> bool {
        let waiting: u32 = m.notes_waiting.values().sum();
        w.set_all_notes_waiting(waiting as i32);
        w.set_noting(m.notes.folder().is_some());
        if m.notes.folder().is_none() {
            return false;
        }
        let shared = |n: &Note| Shared {
            id: n.note.to_string().into(),
            text: n.text.as_deref().unwrap_or_default().into(),
            from: match n.from {
                Author::Person => "You wrote this.".into(),
                Author::Chat(chat) => match m.chats.iter().find(|c| c.saved == chat && chat.is_some()) {
                    Some(c) => format!("From the chat \"{}\".", c.title()).into(),
                    None => "From another chat.".into(),
                },
            },
        };
        let n = &m.notes;
        w.set_notes_loaded(n.loaded());
        same_or_set(&w.get_notes(), n.in_use().map(shared).collect(), |v| w.set_notes(v));
        let (asked, count) = n.waiting().map_or((None, 0), |(n, count)| (Some(n), count));
        w.set_note_waiting(asked.map(shared).unwrap_or_default());
        w.set_note_waiting_count(count as i32);
        let old = asked.and_then(|a| a.replaces).map(|old| {
            n.find(old).and_then(|o| o.text.as_deref()).unwrap_or("A note that is not in use any more.")
        });
        w.set_note_replaces(old.unwrap_or_default().into());
        w.set_note_removing(n.removing().map(shared).unwrap_or_default());
        let writing = n.writing();
        w.set_note_saving(writing.is_some_and(|w| w.saving));
        w.set_note_correcting(
            writing.and_then(|w| w.changes.as_ref()).map(|n| n.note.to_string()).unwrap_or_default().into(),
        );
        if self.note_box.replace(n.given_back) != n.given_back {
            w.set_note_draft(writing.map(|w| w.text.as_str()).unwrap_or_default().into());
        }
        w.set_note_writing(writing.is_some());
        w.set_notes_failing(n.failing());
        let now = Instant::now();
        w.set_may_note(m.may_change_notes(now));
        n.settling(now)
    }

    /// Goes to the end of the conversation. The list only learns how tall new rows are by drawing
    /// them, so this is done again a few times.
    fn to_end(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        let left = Cell::new(6);
        self.end.start(slint::TimerMode::Repeated, Duration::from_millis(25), move || {
            let Some(app) = app.upgrade() else { return };
            left.set(left.get() - 1);
            if let Some(w) = app.window.upgrade() {
                w.invoke_to_end();
            }
            if left.get() == 0 {
                app.end.stop();
            }
        });
        if let Some(w) = self.window.upgrade() {
            w.invoke_to_end();
        }
    }

    /// Brings the rows up to date. Returns whether any changed.
    fn show(&self, m: &Model, c: &Chat) -> bool {
        let mut s = self.shown.borrow_mut();
        let view = self.prefs.borrow().view;
        if s.chat != Some(c.id) || s.view != view {
            *s = Shown { chat: Some(c.id), view, ..Shown::default() };
            self.rows.set_vec(Vec::new());
        } else if s.version == c.version
            && s.given_back == c.given_back
            && s.items.iter().all(|(item, was, _)| *was == other(m, item))
        {
            return false;
        }
        s.version = c.version;
        s.given_back = c.given_back;
        let mut at = 0;
        let mut changed = false;
        for (i, item) in c.items.iter().enumerate() {
            let other = other(m, item);
            if let Some((old, was, n)) = s.items.get(i) {
                if old == item && *was == other {
                    at += n;
                    continue;
                }
            }
            changed = true;
            let new = rows(i, item, &other, view, &c.folder);
            let had = s.items.get(i).map_or(0, |x| x.2);
            for (j, row) in new.iter().enumerate() {
                if j >= had {
                    self.rows.insert(at + j, row.clone());
                } else if self.rows.row_data(at + j).as_ref() != Some(row) {
                    self.rows.set_row_data(at + j, row.clone());
                }
            }
            for _ in new.len()..had {
                self.rows.remove(at + new.len());
            }
            at += new.len();
            if i < s.items.len() {
                s.items[i] = (item.clone(), other, new.len());
            } else {
                s.items.push((item.clone(), other, new.len()));
            }
        }
        s.items.truncate(c.items.len());
        while self.rows.row_count() > at {
            self.rows.remove(at);
            changed = true;
        }
        changed
    }
}

/// For timers, which must not keep a closed window.
fn refresh(app: &std::rc::Weak<App>) {
    if let Some(app) = app.upgrade() {
        app.refresh();
    }
}

/// Where pasted pictures are kept until their chat is deleted.
fn pictures() -> Option<PathBuf> {
    Some(proven_link::home()?.join(proven_link::PICTURES))
}

fn keep_picture(p: &arboard::ImageData) -> Result<PathBuf, String> {
    let folder = pictures().ok_or("There is no folder for this app's own files.")?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let at = folder.join(format!("{time}.png"));
    let file = std::fs::File::create_new(&at).map_err(|e| e.to_string())?;
    let size = |n: usize| u32::try_from(n).map_err(|e| e.to_string());
    let written = (|| {
        let mut png = png::Encoder::new(std::io::BufWriter::new(file), size(p.width)?, size(p.height)?);
        png.set_color(png::ColorType::Rgba);
        let mut png = png.write_header().map_err(|e| e.to_string())?;
        png.write_image_data(&p.bytes).map_err(|e| e.to_string())?;
        png.finish().map_err(|e| e.to_string())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&at);
    }
    written.map(|()| at)
}

/// Deletes a picture that was pasted and is not used after all. Other files are the person's own.
fn forget_picture(file: &str) {
    let file = Path::new(file);
    if pictures().is_some_and(|p| file.parent() == Some(&p)) {
        let _ = std::fs::remove_file(file);
    }
}

fn status(c: &Chat) -> &'static str {
    match c.status {
        _ if c.starting => "Starting",
        _ if c.thread.is_none() => "",
        Status::Starting => "Starting",
        Status::Idle => "Ready",
        Status::Working => "Working",
        Status::Waiting => "Needs you",
    }
}

/// What the start page of a project says about the chats that Claude starts. They get the mode of this one.
fn project_hint(mode: Mode) -> &'static str {
    match mode {
        Mode::Ask => "Claude starts chats in this folder as needed. They ask you before they change anything, unless you choose otherwise.",
        Mode::Edits => "Claude starts chats in this folder as needed. They change files without asking you, as this chat does.",
        Mode::Plan => "Claude starts chats in this folder as needed. They only look around and make plans, as this chat does, until you choose otherwise.",
    }
}

/// What this item says about another chat.
fn other(m: &Model, item: &Item) -> Other {
    let find = |chat: &u64| m.chats.iter().find(|c| c.saved == Some(*chat));
    match item {
        Item::Passed { from, .. } => {
            Some((find(from).map_or("another chat".into(), |c| format!("\"{}\"", c.title())), ""))
        }
        Item::Began { chat, title } => Some(match find(chat) {
            Some(c) => (c.title(), outcome(c)),
            None => (title.clone(), ""),
        }),
        _ => None,
    }
}

/// How a chat that Claude started is getting on.
fn outcome(c: &Chat) -> &'static str {
    match status(c) {
        "" => "Ended",
        "Ready" if c.failed => "Stopped",
        "Ready" => "Done",
        s => s,
    }
}

/// The beginning of a text that is too long to be shown at once.
fn beginning(s: &str) -> Option<String> {
    let lines = s.lines().take(6).collect::<Vec<_>>().join("\n");
    let short: String = lines.chars().take(500).collect();
    (short.trim_end().len() < s.trim_end().len()).then(|| short.trim_end().to_owned())
}

fn same_or_set<T: Clone + PartialEq + 'static>(old: &ModelRc<T>, new: Vec<T>, set: impl FnOnce(ModelRc<T>)) {
    if !old.iter().eq(new.iter().cloned()) {
        set(ModelRc::new(VecModel::from(new)));
    }
}

fn words(s: &str) -> StyledText {
    StyledText::from_markdown(s).unwrap_or_else(|_| StyledText::from_plain_text(s))
}

/// A heading that is already partly bold is left as it is.
fn bold(s: &str) -> StyledText {
    if s.contains('*') {
        words(s)
    } else {
        words(&format!("**{s}**"))
    }
}

/// The name of the notification about a chat. Another window can have another number for the same chat.
fn tag(id: u64, saved: Option<u64>) -> String {
    saved.map_or_else(|| format!("new-{}-{id}", std::process::id()), |s| s.to_string())
}

fn rows(i: usize, item: &Item, other: &Other, view: View, folder: &str) -> Vec<Row> {
    let row = |kind, words, s: &str| Row { kind, words, plain: s.into(), item: i as i32, ..Row::default() };
    let plain = |kind, s: &str| row(kind, StyledText::from_plain_text(s), s);
    let (title, state) = other.as_ref().map_or(("", ""), |(title, state)| (title.as_str(), *state));
    match item {
        Item::Passed { text, open, .. } => {
            let open = *open != (view == View::Everything);
            let short = beginning(text);
            let shown = short.as_deref().filter(|_| !open).unwrap_or(text);
            let shown = row(Kind::Passed, words(shown), shown);
            let press = short.as_ref().map_or("", |_| if open { "Show less" } else { "Show all" });
            vec![Row { label: format!("From {title}").into(), outcome: press.into(), ..shown }]
        }
        Item::Began { .. } => {
            let label = "Started a chat".into();
            let waiting = state == "Needs you";
            vec![Row {
                label,
                detail: title.into(),
                outcome: state.into(),
                waiting,
                ..plain(Kind::Began, "")
            }]
        }
        Item::Said(s) => {
            let (words, with) = files::split(s);
            let with = with.into_iter().map(files::label).collect::<Vec<_>>().join("\n");
            vec![Row { label: with.into(), ..plain(Kind::Said, words) }]
        }
        Item::Note(s) => vec![plain(Kind::Note, s)],
        Item::Earlier(_) => vec![Row { label: "Show earlier messages".into(), ..plain(Kind::Tool, "") }],
        Item::Reply { text, .. } => blocks(text)
            .into_iter()
            .map(|b| match b {
                Block::Text(s) => row(Kind::Text, words(&s), &s),
                Block::Heading(1 | 2, s) => row(Kind::Large, bold(&s), &s),
                Block::Heading(_, s) => row(Kind::Heading, bold(&s), &s),
                Block::Quote(s) => row(Kind::Quote, words(&s), &s),
                Block::Code { language, text } => Row { label: language.into(), ..plain(Kind::Code, &text) },
            })
            .collect(),
        // The row with the chat that it started says it.
        Item::Tool { tool, done: Some((true, _)), open: false, .. }
            if view != View::Everything && tool == "mcp__proven-memory__start_chat" =>
        {
            vec![]
        }
        // Something that went wrong or was refused can be the reason for what Claude says. What was changed is not
        // always known.
        Item::Tool { tool, change: None, allowed, done, open: false, .. }
            if view == View::Answers
                && !matches!(tool.as_str(), "Edit" | "MultiEdit" | "Write" | "NotebookEdit")
                && *allowed != Some(false)
                && !matches!(done, Some((false, _))) =>
        {
            vec![]
        }
        Item::Tool { call, tool, details, allowed, done, change, open } => {
            let outcome = match (allowed, done) {
                (Some(false), _) => "You said no",
                (Some(true), None) => "You allowed it",
                // The history does not say how it went.
                (None, None) if call.is_empty() => "",
                (None, None) => "Not finished",
                (_, Some((true, _))) => "",
                (_, Some((false, _))) => "Failed",
            };
            let name = match tool.as_str() {
                "mcp__proven-memory__remember" => "Save a shared note",
                "mcp__proven-memory__recall" => "Read shared notes",
                "mcp__proven-memory__start_chat" => "Start a chat",
                "mcp__proven-memory__message_chat" => "Write to a chat",
                "mcp__proven-memory__list_chats" => "Look at the chats",
                "mcp__proven-memory__end_chat" => "End a chat",
                "ExitPlanMode" => "Finished the plan",
                "EnterPlanMode" => "Began to plan",
                other => other,
            };
            // A file in the folder of the chat is named from there.
            let mut detail = summary(details);
            if matches!(tool.as_str(), "Read" | "Edit" | "MultiEdit" | "Write" | "NotebookEdit") {
                detail =
                    changes::within(&detail, folder).filter(|d| !d.is_empty()).unwrap_or(&detail).to_owned();
            }
            // A press closes it when all are open.
            let open = *open != (view == View::Everything);
            let head = Row {
                open,
                label: name.into(),
                detail: detail.into(),
                outcome: change
                    .as_ref()
                    .map_or(outcome.into(), |c| format!("+{} \u{2212}{}", c.added, c.removed).into()),
                ..plain(Kind::Tool, "")
            };
            let mut all = vec![head];
            if open {
                all.push(Row { label: "Asked".into(), ..plain(Kind::Code, details) });
                if let Some((_, result)) = done {
                    all.push(Row { label: "Result".into(), ..plain(Kind::Code, result) });
                }
            }
            all
        }
    }
}
