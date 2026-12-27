//! The window. It shows the model and passes on presses, and nothing else.
#![cfg_attr(windows, windows_subsystem = "windows")]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod ui {
    slint::include_modules!();
}
use proven_link::{open, Author, Message, Mode, Note, OpenError, Sender, Status};
use proven_window::list::{lines, order, Line};
use proven_window::markdown::{blocks, web, Block};
use proven_window::model::{short_folder, summary, Chat, Item, Model, USUAL};
use proven_window::notes::Notes;
use proven_window::prefs::{Appearance, Prefs, Theme};
use slint::{ComponentHandle, Model as _, ModelRc, SharedString, StyledText, Timer, VecModel};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};
use ui::{Choice, Entry, Kind, Main, Row, Shared};

/// The least time between two drawings while a reply arrives.
const FRAME: Duration = Duration::from_millis(33);

/// The names that `claude` knows its models by, what the person sees, and what each is for.
const MODELS: [(&str, &str, &str); 5] = [
    (USUAL, "Default model", "What your account or settings choose"),
    ("opus", "Opus", "For most coding and other work with many steps"),
    ("sonnet", "Sonnet", "For lighter tasks with a clear goal"),
    ("haiku", "Haiku", "Fast, for simple tasks"),
    ("fable", "Fable", "For the hardest and longest tasks"),
];

/// The modes in the order of the menu, what the person sees, and what each does.
const MODES: [(Mode, &str, &str, &str); 3] = [
    (Mode::Ask, "ask", "Manual", "Asks before it changes files or runs commands"),
    (Mode::Edits, "edits", "Accept edits", "Changes and deletes files in the folder without asking"),
    (Mode::Plan, "plan", "Plan", "Looks around and makes a plan first"),
];

enum News {
    Connected(Sender, u32),
    Lost(String),
    Message(Message),
}

/// The rows on the screen, and which item each came from, so that only what changed is made again.
#[derive(Default)]
struct Shown {
    chat: Option<u64>,
    version: u64,
    given_back: u64,
    /// For each item: a copy to compare with, and how many rows it has.
    items: Vec<(Item, usize)>,
}

struct App {
    window: slint::Weak<Main>,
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
    let window = Main::new().map_err(|e| format!("The window could not be opened: {e}"))?;
    let (news, incoming) = channel();
    let told = Arc::new(AtomicBool::new(false));
    let app = Rc::new(App {
        window: window.as_weak(),
        model: RefCell::default(),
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
        follow: Cell::new(true),
        drawn: Cell::new(Instant::now()),
    });
    window.set_rows(ModelRc::from(app.rows.clone()));
    if !cfg!(windows) {
        window.global::<ui::Look>().set_mono("DejaVu Sans Mono".into());
    }
    app.model.borrow_mut().modes = app.prefs.borrow().modes.clone();
    app.model.borrow_mut().new_chat(Instant::now());
    connect_presses(&window, &app);
    app.refresh();
    window.invoke_focus_box();

    HERE.with(|h| *h.borrow_mut() = Some(Rc::clone(&app)));
    let tell = move |n: News| {
        if news.send(n).is_err() {
            return false;
        }
        told.swap(true, Ordering::AcqRel)
            || slint::invoke_from_event_loop(|| HERE.with(|h| h.borrow().iter().for_each(App::hear))).is_ok()
    };
    std::thread::Builder::new()
        .name("link".into())
        .spawn(move || listen(&tell))
        .map_err(|e| e.to_string())?;
    let done = window.run().map_err(|e| e.to_string());
    HERE.with(|h| h.borrow_mut().take());
    app.finish();
    app.sender.take(); // Says goodbye. Threads carry on.
    done
}

thread_local! {
    /// The app, for the thread that draws.
    static HERE: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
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
    w.on_new_chat(on(app, |m| m.new_chat(Instant::now())));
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
        a.model.borrow_mut().choose_model(&name);
        a.refresh();
    });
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
    w.on_browse(move || a.browse());
    let a = Rc::clone(app);
    w.on_send(move |t| {
        let taken = a.model.borrow_mut().say(&t);
        a.follow.set(true);
        a.refresh();
        a.to_end();
        // If it could not be sent after all, the words are back in the box and must stay there.
        taken && a.model.borrow().chat().is_some_and(|c| c.draft.is_empty())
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
        a.model.borrow_mut().open_tool(i as usize);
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

    /// Changes how the window is, and keeps that for the next time.
    fn prefer(self: &Rc<Self>, f: impl Fn(&mut Prefs)) {
        let home = proven_link::home().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound));
        match home.and_then(|h| Prefs::change(&h, &f)) {
            Ok(p) => *self.prefs.borrow_mut() = p,
            Err(e) => {
                f(&mut self.prefs.borrow_mut());
                self.model.borrow_mut().problem =
                    Some(format!("Your choice could not be saved for the next time: {e}"));
            }
        }
        self.refresh();
    }

    /// The window is gone. What the person confirmed is still carried out.
    fn finish(&self) {
        let until = Instant::now() + Duration::from_secs(10);
        self.post();
        while self.sender.borrow().is_some() && self.model.borrow().busy_deleting() {
            match self.news.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(News::Message(m)) => {
                    let mut model = self.model.borrow_mut();
                    model.receive(m, Instant::now());
                    model.start_nothing();
                }
                _ => return,
            }
            self.post();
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
            let app = Rc::clone(self);
            let wait = FRAME.saturating_sub(self.drawn.get().elapsed());
            self.frame.start(slint::TimerMode::SingleShot, wait, move || app.refresh());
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
        self.post();
        let modes = std::mem::take(&mut self.model.borrow_mut().keep_modes);
        if !modes.is_empty() {
            return self.prefer(|p| p.modes.extend(modes.iter().cloned()));
        }
        self.drawn.set(Instant::now());
        let Some(w) = self.window.upgrade() else { return };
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
            heading: false,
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
            Line::Chat(c) => entry(c),
        });
        same_or_set(&w.get_chats(), entries.collect(), |v| w.set_chats(v));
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
        w.set_saved(c.saved.is_some());
        w.set_chat(c.id.to_string().into());
        w.set_nothing_found(m.searched && m.found.is_empty());
        w.set_can_delete(m.connected && c.may_delete());
        w.set_pinned(entry(c).pinned);
        w.set_folder(c.folder.trim().into());
        w.set_folder_name(short_folder(c.folder.trim()).into());
        let known = m.trusted.iter().take(8).map(|f| Choice {
            id: f.into(),
            text: short_folder(f).into(),
            hint: f.into(),
            on: *f == c.folder,
            off: false,
        });
        let browse = cfg!(windows).then(|| Choice {
            id: "browse".into(),
            text: "Open folder…".into(),
            ..Choice::default()
        });
        same_or_set(&w.get_folders(), known.chain(browse).collect(), |v| w.set_folders(v));
        // What a chat from an earlier time runs with is not known here.
        let model = c.model.as_deref().or((c.fresh() || c.usual).then_some(USUAL));
        let name = MODELS.iter().find(|(id, ..)| Some(*id) == model).map_or("Model", |(_, name, _)| name);
        w.set_model_name(name.into());
        w.set_may_model(m.may_choose_model());
        let models = MODELS.iter().map(|(id, name, hint)| Choice {
            id: (*id).into(),
            text: (*name).into(),
            hint: (*hint).into(),
            on: Some(*id) == model,
            off: false,
        });
        same_or_set(&w.get_models(), models.collect(), |v| w.set_models(v));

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
        w.set_may_resume(may_resume);
        if m.connected
            && ((m.stopped && !may_resume)
                || deleting == Some(false)
                || notes_settle
                || (c.look.is_some() && !may_trust)
                || (!c.cards.is_empty() && !may))
        {
            let app = Rc::clone(self);
            self.settle
                .start(slint::TimerMode::SingleShot, Duration::from_millis(150), move || app.refresh());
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
        let changed = self.show(c);
        if given_back {
            w.set_draft(c.draft.as_str().into());
        }
        drop(m);
        if changed && self.follow.get() {
            self.to_end();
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
                    Some(c) => format!("From the chat “{}”.", c.title()).into(),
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
        let app = Rc::clone(self);
        let left = Cell::new(6);
        self.end.start(slint::TimerMode::Repeated, Duration::from_millis(25), move || {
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
    fn show(&self, c: &Chat) -> bool {
        let mut s = self.shown.borrow_mut();
        if s.chat != Some(c.id) {
            *s = Shown { chat: Some(c.id), ..Shown::default() };
            self.rows.set_vec(Vec::new());
        } else if s.version == c.version && s.given_back == c.given_back {
            return false;
        }
        s.version = c.version;
        s.given_back = c.given_back;
        let mut at = 0;
        let mut changed = false;
        for (i, item) in c.items.iter().enumerate() {
            if let Some((old, n)) = s.items.get(i) {
                if old == item {
                    at += n;
                    continue;
                }
            }
            changed = true;
            let new = rows(i, item);
            let had = s.items.get(i).map_or(0, |x| x.1);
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
                s.items[i] = (item.clone(), new.len());
            } else {
                s.items.push((item.clone(), new.len()));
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

fn rows(i: usize, item: &Item) -> Vec<Row> {
    let row = |kind, words, s: &str| Row { kind, words, plain: s.into(), item: i as i32, ..Row::default() };
    let plain = |kind, s: &str| row(kind, StyledText::from_plain_text(s), s);
    match item {
        Item::Said(s) => vec![plain(Kind::Said, s)],
        Item::Note(s) => vec![plain(Kind::Note, s)],
        Item::Earlier(_) => vec![Row { label: "Show what was said earlier".into(), ..plain(Kind::Tool, "") }],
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
        Item::Tool { tool, details, allowed, done, open, .. } => {
            let outcome = match (allowed, done) {
                (Some(false), _) => "You said no",
                (Some(true), None) => "You allowed it",
                (None, None) => "",
                (_, Some((true, _))) => "Done",
                (_, Some((false, _))) => "Failed",
            };
            let name = match tool.as_str() {
                "mcp__proven-memory__remember" => "Save a shared note",
                "mcp__proven-memory__recall" => "Read shared notes",
                "ExitPlanMode" => "Finished the plan",
                "EnterPlanMode" => "Began to plan",
                other => other,
            };
            let head = Row {
                label: name.into(),
                detail: summary(details).into(),
                outcome: outcome.into(),
                ..plain(Kind::Tool, "")
            };
            let mut all = vec![head];
            if *open {
                all.push(Row { label: "Asked".into(), ..plain(Kind::Code, details) });
                if let Some((_, result)) = done {
                    all.push(Row { label: "Result".into(), ..plain(Kind::Code, result) });
                }
            }
            all
        }
    }
}
