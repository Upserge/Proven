//! The window. It shows the model and passes on presses, and nothing else.
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(target_os = "macos")]
mod mac;
mod notify;
mod studio;
mod update_loop;
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod ui {
    slint::include_modules!();
}
use proven_link::{
    join, make_way, open, Author, Effort, Message, Mode, Note, OpenError, Request, Sender, Status, Team,
    UNHEARD,
};
use proven_terminal::{Paint, Run, Terminal};
use proven_window::browse::{self, Browse, Done, Job, Shown as Seen};
use proven_window::changes::{self, Sign};
use proven_window::files;
use proven_window::greetings;
use proven_window::keys;
use proven_window::list::{lines, order, Line};
use proven_window::markdown::{blocks, web, Block};
use proven_window::model::{short_folder, summary, Alert, Chat, Item, Model, Tell, SETTLE, USUAL};
use proven_window::notes::Notes;
use proven_window::prefs::{Appearance, Prefs, Theme, View};
use proven_window::updates::Stage;
use proven_window::usage;
use slint::winit_030::{winit, winit::event::WindowEvent, EventResult, WinitWindowAccessor};
use slint::{
    CloseRequestResponse, ComponentHandle, Model as _, ModelRc, SharedString, StyledText, Timer, VecModel,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender as Sending};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use ui::{
    Act, Changed, Choice, Entry, FileAct, FileLine, FileShown, Kind, Main, Pane, Piece, Pieces, Row, Shared,
    TermAct, Used, WebAct,
};

/// The least time between two drawings while a reply arrives.
const FRAME: Duration = Duration::from_millis(33);

/// How long the stroke is there that crosses the chat when Claude has finished something.
const STROKE: Duration = Duration::from_millis(2100);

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
    /// Also whether the background process is from before an update.
    Connected(Sender, u32, bool),
    /// Why, and whether chats still run in the background process of another version.
    Lost(String, bool),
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

/// What belongs to a place on the screen where a chat can be: the left one or the right one.
struct Place {
    rows: Rc<VecModel<Row>>,
    shown: RefCell<Shown>,
    end: Timer,
    /// The person is at the end of the conversation and wants to stay there.
    follow: Cell<bool>,
}

impl Default for Place {
    fn default() -> Self {
        Self {
            rows: Rc::default(),
            shown: RefCell::default(),
            end: Timer::default(),
            follow: Cell::new(true),
        }
    }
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

/// The files of the folders that the panel showed, and the thread that reads and writes them.
#[derive(Default)]
struct Files {
    all: HashMap<String, Browse>,
    /// The folder that is shown, and which text of which file is in the box.
    folder: String,
    given: Option<(String, u64)>,
    lines: usize,
    work: Option<(Sending<Job>, Receiver<Done>)>,
}

struct OneTerminal {
    of: Terminal,
    /// The window that shows it. It goes to another one if its window goes away by itself.
    window: Arc<AtomicU64>,
    /// Something new is in it, and the window has been told.
    told: Arc<AtomicBool>,
}

/// The terminals of the folders that had one, and what is drawn of the one that is shown.
#[derive(Default)]
struct Terminals {
    all: HashMap<String, OneTerminal>,
    /// The text that is marked.
    marked: String,
    /// The folder where a text of so many lines was to be pasted.
    held: Option<(String, String, usize)>,
    /// Which one is drawn, and whether in the dark.
    shown: (String, bool),
    rows: Vec<Vec<Run>>,
    drawn: Rc<VecModel<Pieces>>,
    /// Why the last one did not start, and in which folder.
    trouble: Option<(String, String)>,
}

struct App {
    /// Tells the open windows apart.
    id: u64,
    window: slint::Weak<Main>,
    /// The window is for one chat. The main window has all chats.
    solo: bool,
    /// The number of that chat in the history. It gets another one if it was deleted and goes on.
    only: Cell<Option<u64>>,
    /// The person closed it, and something they confirmed is still carried out.
    closed: Cell<bool>,
    /// Chats still run in the background process of another version.
    older: RefCell<String>,
    /// What the bars above the chat say, and since when. They move when one of them goes away.
    bars: RefCell<(String, Option<Instant>)>,
    /// The background process is from before an update, and was asked to leave.
    old: Cell<bool>,
    /// The number of the request, until it is answered with no.
    leaving: Cell<Option<u64>>,
    /// One has left. If the next one is old too, the programs on the disk are, so it stays.
    left: Cell<bool>,
    /// Why there was no connection, as the person was told last.
    lost: RefCell<String>,
    model: RefCell<Model>,
    prefs: RefCell<Prefs>,
    sender: RefCell<Option<Sender>>,
    news: Receiver<News>,
    /// News is waiting, and somebody has been told.
    told: Arc<AtomicBool>,
    places: [Place; 2],
    link: RefCell<String>,
    /// Which version of the written note is in its box.
    note_box: Cell<u64>,
    frame: Timer,
    settle: Timer,
    names: RefCell<Names>,
    /// The file that the page with changes shows, and what its lines were made from.
    file: RefCell<String>,
    lines_of: RefCell<(u64, Option<changes::Changed>)>,
    drawn: Cell<Instant>,
    files: RefCell<Files>,
    /// Looks at the files again and again while they are shown.
    watch: Timer,
    /// Saves what was typed into a file, a moment after the last key.
    keep: Timer,
    /// The person was told that closing the window loses edits.
    warned: Cell<bool>,
    /// The same about a restart.
    told_restart: RefCell<Option<(Instant, String)>>,
    terminals: RefCell<Terminals>,
    /// Draws the terminal, not more often than anyone can see.
    paint: Timer,
    web: Web,
    studio: Rc<studio::Studio>,
}

/// The page from the web, one for the window. It stays while the person looks at something else.
#[derive(Default)]
struct Web {
    #[cfg(windows)]
    page: RefCell<Option<proven_browser::Page>>,
    now: RefCell<proven_browser::Now>,
    /// Where the person was or wanted to go last.
    #[cfg(windows)]
    asked: RefCell<String>,
    /// Where it belongs in the window, and whether it is to be shown.
    at: Cell<(f32, f32, f32, f32, bool)>,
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
    #[cfg(windows)]
    proven_update::mark_open();
    let tell = |stage: Stage| {
        // Fails when the last window has closed.
        let _ = slint::invoke_from_event_loop(move || {
            set_stage(stage);
        });
    };
    let ask = update_loop::begin(tell);
    #[cfg(target_os = "macos")]
    mac::prepare()?;
    UPDATE.with_borrow_mut(|u| u.1 = ask);
    open_window(Model::default(), None)?;
    // It ends when the last window is closed.
    let done = slint::run_event_loop().map_err(|e| e.to_string());
    let (all, senders) = finish_all();
    if let Some(s) = senders.first().filter(|_| AGAIN.get()) {
        // Refused while chats run. Then the new window goes on with this one, if it can.
        let _ = s.send(Request::Quit {});
    }
    drop(senders); // Says goodbye. Threads carry on.
    drop(all);
    if AGAIN.get() {
        let new = update_loop::programs().map(|p| p.join(update_loop::WINDOW)).unwrap_or_default();
        if let Err(e) = std::process::Command::new(new).spawn() {
            let e = format!("The new version could not be opened: {e}");
            // There is no window left to say it in.
            #[cfg(windows)]
            rfd::MessageDialog::new().set_title("Proven").set_description(&e).show();
            return Err(e);
        }
    }
    done
}

/// The windows are gone, or about to be. What is left of them, and their connections.
fn finish_all() -> (Vec<(Main, Rc<App>)>, Vec<Sender>) {
    let all = OPEN.take();
    all.iter().for_each(|(_, app)| app.finish());
    let senders = all.iter().filter_map(|(_, app)| app.sender.take()).collect();
    (all, senders)
}

/// Has the person's own file dialogs, and a program that shows where a file is.
const DIALOGS: bool = cfg!(any(windows, target_os = "macos"));

thread_local! {
    /// The open windows, for the thread that draws.
    static OPEN: RefCell<Vec<(Main, Rc<App>)>> = const { RefCell::new(vec![]) };
    static LAST: Cell<u64> = const { Cell::new(0) };
    /// How far an update is, and what makes it look for one now. `None` if this copy was not installed.
    static UPDATE: RefCell<(Stage, Option<Sending<()>>)> = const { RefCell::new((Stage::Quiet, None)) };
    /// The person wants the new version to open once this one has closed.
    static AGAIN: Cell<bool> = const { Cell::new(false) };
    /// When a restart was held up by a question, or first offered.
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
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
        solo: only.is_some(),
        only: Cell::new(only),
        closed: Cell::default(),
        older: RefCell::default(),
        bars: RefCell::default(),
        left: Cell::default(),
        old: Cell::default(),
        leaving: Cell::default(),
        lost: RefCell::default(),
        model: RefCell::new(model),
        prefs: RefCell::new(
            proven_link::home().map(|h| Prefs::load(&h).unwrap_or_default()).unwrap_or_default(),
        ),
        sender: RefCell::default(),
        news: incoming,
        told: Arc::clone(&told),
        places: Default::default(),
        link: RefCell::default(),
        note_box: Cell::default(),
        frame: Timer::default(),
        settle: Timer::default(),
        names: RefCell::default(),
        file: RefCell::default(),
        lines_of: RefCell::default(),
        drawn: Cell::new(Instant::now()),
        files: RefCell::default(),
        watch: Timer::default(),
        keep: Timer::default(),
        warned: Cell::default(),
        told_restart: RefCell::default(),
        terminals: RefCell::default(),
        paint: Timer::default(),
        web: Web::default(),
        studio: Rc::default(),
    });
    window.set_solo(only.is_some());
    window.set_first_rows(ModelRc::from(app.places[0].rows.clone()));
    window.set_term_rows(ModelRc::from(app.terminals.borrow().drawn.clone()));
    window.set_second_rows(ModelRc::from(app.places[1].rows.clone()));
    if !cfg!(windows) {
        let mono = if cfg!(target_os = "macos") { "Menlo" } else { "DejaVu Sans Mono" };
        window.global::<ui::Look>().set_mono(mono.into());
    }
    window.global::<ui::Look>().on_paint(paint);
    hold(&window);
    window.set_greeting(greetings::next("").into());
    app.model.borrow_mut().modes = app.prefs.borrow().modes.clone();
    if only.is_none() {
        app.model.borrow_mut().new_chat(Instant::now());
    }
    connect_presses(&window, &app);
    connect_files(&window, &app);
    connect_terminal(&window, &app);
    connect_pictures(&window, &app);
    window.set_has_web(cfg!(windows));
    window.set_version(proven_link::APP.into());
    connect_web(&window, &app);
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
    // What it asks is only there now.
    app.model.borrow_mut().uncovered(Instant::now());
    OPEN.with_borrow_mut(|all| all.push((window, app)));
    Ok(())
}

/// What to paint for a place in the window. Nothing when the theme is not painted, or there is no room.
fn work(
    (theme, dark, what, phase): (i32, bool, i32, f32),
    (width, height, scale): (f32, f32, f32),
    (below, words, more): (slint::Color, slint::Color, slint::Color),
) -> Option<proven_window::paint::Work> {
    use proven_window::paint::{for_words, paints, Motif, Work};
    let (width, height) = (width.round().max(0.0) as usize, height.round().max(0.0) as usize);
    let (technique, all) = usize::try_from(theme).ok().and_then(|t| paints(t, dark))?;
    // Slint counts the pixels of a picture in 16 bits.
    if width == 0 || height == 0 || width.max(height) > i16::MAX as usize {
        return None;
    }
    let of = |c: slint::Color| [c.red(), c.green(), c.blue()].map(f32::from);
    let motif = match what {
        0 => Motif::Scene,
        1 => Motif::Ground,
        _ => Motif::Moving(phase),
    };
    let paints = if what == 1 { for_words(technique, &all, of(below), &[of(words), of(more)]) } else { all };
    Some(Work { technique, motif, width, height, scale, paints, paper: of(below), dark })
}

fn buffer(work: &proven_window::paint::Work) -> slint::SharedPixelBuffer<slint::Rgb8Pixel> {
    slint::SharedPixelBuffer::clone_from_slice(
        work.paint().as_flattened(),
        work.width as u32,
        work.height as u32,
    )
}

/// One of the pictures of a painted theme, for the exact size it is shown in.
#[allow(clippy::too_many_arguments)]
fn paint(
    theme: i32,
    dark: bool,
    what: i32,
    phase: f32,
    width: f32,
    height: f32,
    scale: f32,
    round: f32,
    below: slint::Color,
    words: slint::Color,
    more: slint::Color,
) -> slint::Image {
    let size = (width * scale, height * scale, scale);
    let Some(work) = work((theme, dark, what, phase), size, (below, words, more)) else {
        return Default::default();
    };
    if round > 0.0 {
        let pixels = proven_window::paint::rounded(&work.paint(), work.width, round * scale);
        return slint::Image::from_rgba8_premultiplied(slint::SharedPixelBuffer::clone_from_slice(
            &pixels,
            work.width as u32,
            work.height as u32,
        ));
    }
    slint::Image::from_rgb8(buffer(&work))
}

/// Paints the two large pictures, the scene and the sidebar, without holding up the window.
fn hold(window: &ui::Main) {
    use proven_window::held::Held;
    let held = [0, 1].map(|_| {
        let window = window.as_weak();
        Held::new(buffer, move || {
            let _ = window.upgrade_in_event_loop(|w| {
                let look = w.global::<ui::Look>();
                look.set_painted_count(look.get_painted_count().wrapping_add(1));
            });
        })
    });
    window.global::<ui::Look>().on_paint_large(
        move |theme, dark, what, width, height, scale, below, words, more, _| {
            let size = (width as f32, height as f32, scale);
            match work((theme, dark, what, 0.0), size, (below, words, more)) {
                Some(work) => slint::Image::from_rgb8(held[usize::from(what == 1)].picture(work)),
                None => Default::default(),
            }
        },
    );
}

/// How far an update is now.
fn set_stage(stage: Stage) {
    let before = UPDATE.with_borrow_mut(|u| std::mem::replace(&mut u.0, stage.clone()));
    if before == stage {
        return;
    }
    if stage.ready() && !before.ready() {
        // The restart takes the place of something else, which a press may still be meant for.
        ASKED.set(Some(Instant::now()));
    }
    windows().iter().for_each(|a| a.refresh());
}

/// Is a window that the person closed not done with what they sent? Then an open one says so.
fn still_sending() -> bool {
    let (closed, open): (Vec<_>, Vec<_>) = windows().into_iter().partition(|a| a.closed.get());
    let busy = closed.iter().any(|a| a.sender.borrow().is_some() && a.model.borrow_mut().closing());
    if let Some(a) = open.first().filter(|_| busy) {
        a.model.borrow_mut().problem =
            Some("A window that you closed is still sending a message. Try again in a moment.".into());
        a.to_front();
    }
    busy
}

/// Closes every window, and opens the new version when they are gone.
fn restart() {
    // A press right after that was meant for something else, or is a second click.
    if ASKED.get().is_some_and(|t| t.elapsed() < SETTLE) {
        return;
    }
    if still_sending() {
        return;
    }
    let open: Vec<_> = windows().into_iter().filter(|a| !a.closed.get()).collect();
    for a in &open {
        // The person has to see what it says, and then presses again.
        if !a.may_restart() {
            ASKED.set(Some(Instant::now()));
            return a.to_front();
        }
    }
    AGAIN.set(true);
    for a in open {
        a.close();
        if let Some(w) = a.window.upgrade() {
            let _ = w.hide();
        }
    }
    let _ = slint::quit_event_loop();
}

fn window_hears(id: u64) {
    if let Some(app) = window(id) {
        app.hear();
    }
}

/// The chats in the background process of another version are being ended.
static ENDING: AtomicBool = AtomicBool::new(false);

/// Keeps a connection to the background process, for as long as anyone wants to hear about it.
fn listen(tell: &dyn Fn(News) -> bool) {
    let mut pause = Duration::from_millis(200);
    loop {
        // Until they have ended, there is nothing to connect to.
        while ENDING.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut older = false;
        let problem = match connect() {
            Ok((sender, mut receiver)) => {
                pause = Duration::from_millis(200);
                let app = proven_update::Version::read(&receiver.app);
                let old = app.is_none_or(|v| v < proven_update::Version::running());
                if !tell(News::Connected(sender, receiver.process, old)) {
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
            Err((e, true)) => {
                // Goes on soon after the person has ended them.
                pause = Duration::from_secs(1);
                older = true;
                e
            }
            Err((e, false)) => e,
        };
        if !tell(News::Lost(problem, older)) {
            return;
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_secs(30));
    }
}

/// The person's folder for this app, and the background process next to this window.
fn engine() -> Result<(PathBuf, PathBuf), String> {
    let home = proven_link::home().ok_or("There is no folder for this app's own files.")?;
    let folder = update_loop::programs().ok_or("The folder of this program is not known.")?;
    Ok((home, folder.join(format!("proven-engine{}", std::env::consts::EXE_SUFFIX))))
}

/// An error also says whether chats still run in the background process of another version.
fn connect() -> Result<(Sender, proven_link::Receiver), (String, bool)> {
    let (home, engine) = engine().map_err(|e| (e, false))?;
    if engine.parent().is_some_and(update_loop::replaced) {
        if !engine.exists() {
            return Err(("Proven is no longer where it was. Quit, and open it again.".into(), false));
        }
        // The program there now is for the next window, so this one may not start it or end it. The person
        // can restart at once, also if this window has not looked for updates since.
        let version = engine.parent().and_then(proven_update::installed);
        let _ = slint::invoke_from_event_loop(move || {
            let ready = Stage::Ready(version.map(|v| v.to_string()).unwrap_or_default());
            set_stage(ready);
        });
        return join(&home, &engine)
            .map_err(|_| ("Another version is installed. Restart Proven to go on.".into(), false));
    }
    open(&home, &engine).map_err(|e| match e {
        OpenError::OtherVersion(why) if why == UNHEARD => {
            ("A chat from before the update has a reply that its main chat has not got yet. Others may still be running. End them all to go on without that reply.".into(), true)
        }
        OpenError::OtherVersion(_) => {
            ("Chats from before the update are still running. End them to go on. They stay saved.".into(), true)
        }
        OpenError::Failed(e) => (format!("The background process could not be started: {e}"), false),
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
    let act = w.global::<Act>();
    let a = Rc::clone(app);
    act.on_turn(move |which| {
        if which != a.at() {
            a.model.borrow_mut().turn();
            a.names.borrow_mut().text.clear();
            if let Some(w) = a.window.upgrade() {
                w.invoke_turned();
                a.show_names(&w, vec![]);
            }
            a.refresh();
        }
    });
    let a = Rc::clone(app);
    w.on_open_beside(move |id| {
        if let Ok(id) = id.parse() {
            a.model.borrow_mut().open_beside(id, Instant::now());
        }
        a.refresh();
        a.to_ends();
    });
    let a = Rc::clone(app);
    w.on_close_pane(move || {
        a.model.borrow_mut().close_pane(Instant::now());
        a.refresh();
        a.to_ends();
    });
    let a = Rc::downgrade(app);
    w.window().on_close_requested(move || {
        if let Some(a) = a.upgrade() {
            if !a.save_files() {
                return CloseRequestResponse::KeepWindowShown;
            }
            a.close();
        }
        CloseRequestResponse::HideWindow
    });
    let close = w.as_weak();
    w.on_close_this(move || {
        // Later, because the window is still handling the key.
        let close = close.clone();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(w) = close.upgrade() {
                w.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
            }
        });
    });
    let small = w.as_weak();
    w.on_minimize(move || small.upgrade().iter().for_each(|w| w.window().set_minimized(true)));
    let a = Rc::clone(app);
    w.on_open_window(move |id| {
        if let Ok(id) = id.parse() {
            a.open_own(id);
        }
    });
    let a = Rc::clone(app);
    w.on_show_all(move || match windows().iter().find(|a| !a.solo && !a.closed.get()) {
        Some(main) => main.to_front(),
        None => {
            if let Err(e) = open_window(Model::default(), None) {
                a.model.borrow_mut().problem = Some(e);
            }
            a.refresh();
        }
    });
    let begin = on(app, |m| m.new_chat(Instant::now()));
    let greeted = w.as_weak();
    w.on_new_chat(move || {
        if let Some(w) = greeted.upgrade() {
            w.set_greeting(greetings::next(&w.get_greeting()).into());
        }
        begin();
    });
    w.on_new_project(on(app, |m| m.new_project(Instant::now())));
    act.on_interrupt(on(app, Model::interrupt));
    w.on_stop_everything(on(app, Model::stop_everything));
    w.on_resume(on(app, |m| m.resume(Instant::now())));
    w.on_uncovered(on(app, |m| m.uncovered(Instant::now())));
    act.on_trust(on(app, |m| m.trust(Instant::now())));
    act.on_do_not_trust(on(app, Model::do_not_trust));
    w.on_ask_delete(on(app, |m| m.ask_delete(Instant::now())));
    w.on_keep(on(app, Model::keep));
    w.on_delete(on(app, |m| m.delete(Instant::now())));
    let a = Rc::clone(app);
    act.on_rename(move |t| {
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
        a.go_to_end();
    });
    let a = Rc::clone(app);
    w.on_step(move |by| {
        let list = order(&a.model.borrow().chats, &a.prefs.borrow());
        a.model.borrow_mut().step(by, &list, Instant::now());
        a.go_to_end();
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
    w.on_set_manual_updates(move |yes| {
        update_loop::MANUAL.store(yes, Ordering::Relaxed);
        a.prefer(|p| p.manual_updates = yes);
    });
    w.on_look_for_updates(|| {
        UPDATE.with_borrow(|(_, ask)| {
            if let Some(ask) = ask {
                let _ = ask.send(());
            }
        });
    });
    // Later, because it closes the window that this comes from.
    w.on_restart(|| Timer::single_shot(Duration::ZERO, restart));
    let a = Rc::clone(app);
    w.on_end_older(move || {
        let may = a.may_end(&a.model.borrow());
        if !may {
            return;
        }
        ENDING.store(true, Ordering::Release);
        // The windows connect by themselves afterwards. If the chats have not ended, they say so again.
        let id = a.id;
        let end = move || {
            let ended =
                engine().and_then(|(home, engine)| make_way(&home, &engine).map_err(|e| e.to_string()));
            ENDING.store(false, Ordering::Release);
            if let Err(e) = ended {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(a) = window(id) {
                        a.model.borrow_mut().problem = Some(format!("The chats could not be ended: {e}"));
                        a.refresh();
                    }
                });
            }
        };
        if std::thread::Builder::new().name("end-older".into()).spawn(end).is_err() {
            ENDING.store(false, Ordering::Release);
        }
        a.refresh();
    });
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
    act.on_add_files(move || a.add_files());
    let a = Rc::clone(app);
    act.on_remove_file(move |i| {
        let gone = a.model.borrow_mut().detach(i as usize);
        gone.iter().for_each(|f| forget_picture(f));
        a.refresh();
    });
    let a = Rc::clone(app);
    act.on_paste(move || a.paste());
    let a = Rc::clone(app);
    act.on_at_cursor(move |text, cursor| {
        {
            let mut n = a.names.borrow_mut();
            (n.text, n.cursor) = (text.into(), usize::try_from(cursor).unwrap_or_default());
        }
        a.suggest();
    });
    let a = Rc::clone(app);
    act.on_pick_name(move |i| a.pick_name(i as usize));
    let a = Rc::clone(app);
    w.window().on_winit_window_event(move |_, e| {
        if let WindowEvent::DroppedFile(f) = e {
            a.attach(vec![f.clone()]);
        }
        #[cfg(windows)]
        if let Some(page) = a.web.page.borrow().as_ref() {
            match e {
                // A page keeps the keys until the window asks for them.
                WindowEvent::MouseInput { .. } => {
                    a.take_keys();
                }
                WindowEvent::Touch(t) if t.phase == winit::event::TouchPhase::Started => {
                    a.take_keys();
                }
                WindowEvent::Moved(_) => page.moved(),
                // The person comes back from another program to where they were.
                WindowEvent::Focused(true) => page.come_back(),
                WindowEvent::Focused(false) => {
                    if let Some(w) = a.window.upgrade().filter(|_| page.entered()) {
                        w.set_web_keys(true);
                    }
                }
                WindowEvent::ScaleFactorChanged { .. } | WindowEvent::Resized(_) => {
                    let id = a.id;
                    // The window itself hears about it after this.
                    let _ = slint::invoke_from_event_loop(move || {
                        window(id).into_iter().for_each(|a| a.place_web());
                    });
                }
                _ => {}
            }
        }
        EventResult::Propagate
    });
    let a = Rc::clone(app);
    w.on_browse(move || a.browse());
    let a = Rc::clone(app);
    act.on_send(move |t| {
        let taken = a.model.borrow_mut().say(&t);
        let saved = a.model.borrow().chat().and_then(|c| c.saved);
        if let Some(saved) = saved.filter(|s| taken && a.prefs.borrow().archived.contains(s)) {
            a.prefer(|p| p.archive(&[saved], false));
        }
        a.go_to_end();
        // If it could not be sent after all, the words are back in the box and must stay there.
        taken && a.model.borrow().chat().is_some_and(|c| c.draft.is_empty() && c.files.is_empty())
    });
    let a = Rc::clone(app);
    act.on_typed(move |t| a.model.borrow_mut().draft(&t));
    let a = Rc::clone(app);
    act.on_answer(move |card, allow| {
        if let Some((Ok(thread), Ok(card))) = card.split_once('/').map(|(t, c)| (t.parse(), c.parse())) {
            a.model.borrow_mut().answer(thread, card, allow, Instant::now());
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    act.on_begin_plan(move |card, edits| {
        if let Some((Ok(thread), Ok(card))) = card.split_once('/').map(|(t, c)| (t.parse(), c.parse())) {
            let then = if edits { Mode::Edits } else { Mode::Ask };
            a.model.borrow_mut().begin_plan(thread, card, then, Instant::now());
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    act.on_scrolled(move |which, at_end| {
        if let Some(p) = a.places.get(which as usize) {
            p.end.stop();
            p.follow.set(at_end);
        }
    });
    let a = Rc::clone(app);
    act.on_resized(move |which| {
        if a.places.get(which as usize).is_some_and(|p| p.follow.get()) {
            a.to_end(which);
        }
    });
    let a = Rc::clone(app);
    act.on_open_tool(move |i| {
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
    act.on_ask_link(move |l| {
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
        a.outside(&link);
        a.refresh();
    });
}

/// The presses in the panel with files.
fn connect_files(w: &Main, app: &Rc<App>) {
    fn on(app: &Rc<App>, f: impl Fn(&mut Browse, &str) + 'static) -> impl Fn(SharedString) + 'static {
        let app = Rc::clone(app);
        move |s| app.on_files(|b| f(b, &s))
    }
    let act = w.global::<FileAct>();
    act.on_toggle(on(app, Browse::toggle));
    act.on_show(on(app, Browse::show));
    act.on_search(on(app, Browse::search));
    let f = on(app, |b, _| b.leave());
    act.on_back(move || f(SharedString::new()));
    let f = on(app, |b, _| b.save());
    act.on_save(move || f(SharedString::new()));
    let f = on(app, |b, _| b.save_over());
    act.on_save_over(move || f(SharedString::new()));
    let f = on(app, |b, _| b.discard());
    act.on_discard(move || f(SharedString::new()));
    let a = Rc::clone(app);
    act.on_typed(move |t| {
        a.warned.set(false);
        a.on_files(|b| b.typed(&t));
        let app = Rc::downgrade(&a);
        a.keep.start(slint::TimerMode::SingleShot, Duration::from_millis(800), move || {
            if let Some(a) = app.upgrade() {
                a.on_files(Browse::save);
            }
        });
    });
    let a = Rc::clone(app);
    act.on_add(move |path| {
        let file = a.file_at(&path);
        a.attach(vec![file]);
    });
    let a = Rc::clone(app);
    w.on_docks(move || {
        a.on_files(Browse::save);
        if a.window.upgrade().is_some_and(|w| w.get_dock() == "terminal") {
            a.start_terminal(false);
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_reveal(move |path| a.reveal(&path));
}

fn connect_pictures(w: &Main, app: &Rc<App>) {
    let art = w.global::<ui::Art>();
    let a = Rc::clone(app);
    art.on_sized(move |which, wide, high| {
        if let Some(w) = a.window.upgrade() {
            a.studio.sized(&w, which as usize, wide, high);
        }
    });
    let a = Rc::clone(app);
    art.on_open(move || {
        a.model.borrow_mut().ask_pictures();
        if let Some(w) = a.window.upgrade() {
            w.invoke_open_pictures();
        }
        a.refresh();
    });
    let a = Rc::clone(app);
    art.on_choose(move |day| {
        a.studio.choose(day);
        a.refresh();
    });
    let a = Rc::clone(app);
    w.on_set_no_picture(move |yes| a.prefer(|p| p.no_picture = yes));
}

fn connect_terminal(w: &Main, app: &Rc<App>) {
    let act = w.global::<TermAct>();
    let a = Rc::clone(app);
    act.on_resized(move |rows, cols| {
        a.on_terminal(|t| t.resize((rows.max(0) as u16, cols.max(0) as u16)));
    });
    let a = Rc::clone(app);
    act.on_key(move |text, shift, control, alt| {
        let held = keys::Held { shift, control, alt };
        let sends = if cfg!(target_os = "macos") { keys::sends_on_mac } else { keys::sends };
        a.on_terminal(|t| t.write(sends(&text, held, t.with(|s| s.application_cursor()))));
    });
    let a = Rc::clone(app);
    act.on_paste(move || {
        if let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
            a.paste_in(text, false);
        }
    });
    let a = Rc::clone(app);
    act.on_paste_all(move |yes| {
        let held = a.terminals.borrow_mut().held.take();
        match held.filter(|(folder, ..)| yes && *folder == a.folder()) {
            Some((_, text, _)) => a.paste_in(text, true),
            None => a.on_terminal(|_| {}),
        }
    });
    let a = Rc::clone(app);
    act.on_mark(move |top, left, bottom, right| {
        let n = |n: i32| n.max(0) as u16;
        let mut text = String::new();
        // Now, because the lines can move on until it is copied.
        a.on_terminal(|t| text = t.between((n(top), n(left)), (n(bottom), n(right))));
        a.terminals.borrow_mut().marked = text;
    });
    let a = Rc::clone(app);
    act.on_copy(move || {
        let text = std::mem::take(&mut a.terminals.borrow_mut().marked);
        a.copy(text);
    });
    let a = Rc::clone(app);
    act.on_scroll(move |by| {
        a.on_terminal(|t| {
            // A program that has the whole screen moves in its own text.
            if t.with(|s| s.alternate_screen()) {
                let key = if by > 0 { keys::UP } else { keys::DOWN }.to_string();
                let key = keys::sends(&key, keys::Held::default(), t.with(|s| s.application_cursor()));
                t.write(key.repeat(by.unsigned_abs() as usize));
            } else {
                t.scroll(by);
            }
        });
    });
    let a = Rc::clone(app);
    act.on_start(move || {
        a.start_terminal(true);
        if let Some(w) = a.window.upgrade() {
            a.show_terminal(&w);
            w.invoke_to_terminal();
        }
    });
}

fn connect_web(w: &Main, app: &Rc<App>) {
    let act = w.global::<WebAct>();
    let a = Rc::clone(app);
    act.on_go(move |typed| {
        let Some(w) = a.window.upgrade() else { return };
        match proven_browser::address(&typed) {
            Ok(address) => a.go(&address),
            Err(why) => w.set_web_wrong(why.into()),
        }
    });
    let a = Rc::clone(app);
    act.on_place(move |x, y, width, height, shown| {
        a.web.at.set((x, y, width, height, shown));
        a.place_web();
    });
    let a = Rc::clone(app);
    act.on_forget(move || {
        if let Some(w) = a.window.upgrade() {
            w.set_web_typed(a.web.now.borrow().address.as_str().into());
        }
    });
    let a = Rc::clone(app);
    act.on_outside(move || {
        let address = a.web.now.borrow().address.clone();
        if web(&address) {
            a.outside(&address);
        } else {
            a.model.borrow_mut().problem = Some("This address cannot be opened in your browser.".into());
        }
        a.refresh();
    });
    #[cfg(windows)]
    {
        let on = |f: fn(&proven_browser::Page)| {
            let a = Rc::clone(app);
            move || a.web.page.borrow().iter().for_each(f)
        };
        act.on_back(on(proven_browser::Page::back));
        act.on_forward(on(proven_browser::Page::forward));
        let a = Rc::clone(app);
        act.on_again(move || {
            if let Some(page) = a.web.page.borrow().as_ref() {
                let loading = a.web.now.borrow().loading;
                return if loading { page.stop() } else { page.reload() };
            }
            // It has stopped working, or never started.
            let address = a.web.asked.borrow().clone();
            a.go(&address);
        });
    }
}

impl App {
    /// The folder of the chat that the person used last.
    fn folder(&self) -> String {
        self.model.borrow().chat().map(|c| c.folder.trim().to_owned()).unwrap_or_default()
    }

    /// Opens an address in the person's own browser.
    fn outside(&self, link: &str) {
        if !web(link) {
            return;
        }
        let mut c = if cfg!(windows) {
            let system = std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
            let mut c = std::process::Command::new(system.join(r"System32\rundll32.exe"));
            c.arg("url.dll,FileProtocolHandler");
            c
        } else {
            let open = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
            std::process::Command::new(open)
        };
        if let Err(e) = c.arg(link).spawn() {
            self.model.borrow_mut().problem = Some(format!("The browser could not be opened: {e}"));
        }
    }

    #[cfg(windows)]
    fn go(self: &Rc<Self>, address: &str) {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Some(w) = self.window.upgrade() else { return };
        w.set_web_wrong("".into());
        w.set_web_open(true);
        *self.web.asked.borrow_mut() = address.to_owned();
        if self.web.page.borrow().is_none() {
            let handle = w.window().with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
                _ => None,
            });
            let Some((handle, home)) = handle.flatten().zip(proven_link::home()) else {
                return w.set_web_trouble("The page could not be opened: there is no place for it.".into());
            };
            let id = self.id;
            // Later, because it can come from within something that is done with the page.
            let tell = move |told| {
                let _ = slint::invoke_from_event_loop(move || {
                    window(id).into_iter().for_each(|a| a.web_told(&told));
                });
            };
            let page = proven_browser::Page::open(handle, &home.join("browser"), tell);
            *self.web.page.borrow_mut() = Some(page);
            self.place_web();
        }
        // The page is shown again.
        w.set_web_trouble("".into());
        if let Some(page) = self.web.page.borrow().as_ref() {
            page.go(address);
            page.focus();
        }
    }
    #[cfg(not(windows))]
    fn go(&self, _: &str) {}

    #[cfg(windows)]
    fn place_web(&self) {
        let Some(w) = self.window.upgrade() else { return };
        let page = self.web.page.borrow();
        let Some(page) = page.as_ref() else { return };
        let (x, y, width, height, shown) = self.web.at.get();
        let dots = |n: f32| (n * w.window().scale_factor()).round() as i32;
        page.place(dots(x), dots(y), dots(x + width) - dots(x), dots(y + height) - dots(y), shown);
        if !shown && page.has_keys() {
            page.leave();
            // Whoever hid it on purpose moves the keys on.
            w.set_web_keys(false);
        }
    }
    #[cfg(not(windows))]
    fn place_web(&self) {}

    /// The keys are for the window from now on. Says whether the page had them.
    #[cfg(windows)]
    fn take_keys(&self) -> bool {
        let page = self.web.page.borrow();
        let had = page.as_ref().is_some_and(proven_browser::Page::has_keys);
        page.iter().for_each(proven_browser::Page::leave);
        if let Some(w) = self.window.upgrade() {
            w.set_web_keys(false);
        }
        had
    }
    #[cfg(not(windows))]
    fn take_keys(&self) -> bool {
        false
    }

    #[cfg(windows)]
    fn web_told(self: &Rc<Self>, told: &proven_browser::Told) {
        use proven_browser::Told;
        let Some(w) = self.window.upgrade() else { return };
        match told {
            Told::Now(now) => {
                // Not while the person types another one.
                // On the way to another page, the address is still the old one.
                let new = !now.loading || now.address != self.web.now.borrow().address;
                if new && !now.address.is_empty() {
                    if !w.get_web_typing() {
                        w.set_web_typed(now.address.as_str().into());
                    }
                    self.web.asked.borrow_mut().clone_from(&now.address);
                }
                // What was refused before is over.
                if now.loading && !self.web.now.borrow().loading && !w.get_web_typing() {
                    w.set_web_wrong("".into());
                }
                w.set_web_back(now.back);
                w.set_web_forward(now.forward);
                w.set_web_loading(now.loading);
                self.web.now.replace(now.clone());
            }
            Told::Failed(why) => {
                if self.take_keys() {
                    // A page can end just when the person types something into it.
                    w.invoke_to_nowhere();
                }
                w.set_web_trouble(why.into());
                w.set_web_back(false);
                w.set_web_forward(false);
                w.set_web_loading(false);
                self.web.now.borrow_mut().loading = false;
                // The next address starts it anew.
                let page = self.web.page.take();
                drop(page);
            }
            Told::Refused => w.set_web_wrong("This address cannot be opened.".into()),
            Told::Keys => {
                let page = self.web.page.borrow();
                w.set_web_keys(page.as_ref().is_some_and(proven_browser::Page::has_keys));
            }
            Told::Close => {
                self.take_keys();
                w.invoke_toggle_dock("web".into());
            }
            Told::Terminal => {
                self.take_keys();
                w.invoke_toggle_dock("terminal".into());
            }
            Told::Leave => {
                self.take_keys();
                w.invoke_to_address();
            }
        }
    }

    /// Does something with the terminal that is shown.
    fn on_terminal(self: &Rc<Self>, f: impl FnOnce(&Terminal)) {
        if let Some(t) = self.terminals.borrow().all.get(&self.folder()) {
            f(&t.of);
        }
        if let Some(w) = self.window.upgrade() {
            self.show_terminal(&w);
        }
    }

    /// Starts a terminal in the folder of this chat, unless there is one. `again` replaces one that ended.
    fn start_terminal(self: &Rc<Self>, again: bool) {
        let folder = self.folder();
        let Some(w) = self.window.upgrade().filter(|_| !folder.is_empty()) else { return };
        let mut all = self.terminals.borrow_mut();
        if all.all.get(&folder).is_some_and(|t| !(again && t.of.ended())) {
            return;
        }
        let (window_of, told) = (Arc::new(AtomicU64::new(self.id)), Arc::new(AtomicBool::new(false)));
        let (to, new) = (Arc::clone(&window_of), Arc::clone(&told));
        let tell = move || {
            if !new.swap(true, Ordering::AcqRel) {
                let to = Arc::clone(&to);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(a) = window(to.load(Ordering::Acquire)) {
                        a.paint_soon();
                    }
                });
            }
        };
        let size = (w.get_term_fit_rows().max(0) as u16, w.get_term_fit_cols().max(0) as u16);
        match Terminal::open(Path::new(&folder), size, tell) {
            Ok(t) => {
                (all.trouble, all.held) = (None, None);
                all.all.insert(folder, OneTerminal { of: t, window: window_of, told });
            }
            Err(e) => all.trouble = Some((folder, format!("The terminal could not be started: {e}"))),
        }
    }

    fn paint_soon(self: &Rc<Self>) {
        let app = Rc::downgrade(self);
        self.paint.start(slint::TimerMode::SingleShot, FRAME, move || {
            if let Some((a, w)) = app.upgrade().and_then(|a| a.window.upgrade().map(|w| (a, w))) {
                a.show_terminal(&w);
            }
        });
    }

    /// Puts a text into the terminal, or asks first if it has several lines.
    fn paste_in(self: &Rc<Self>, text: String, sure: bool) {
        let mut lines = None;
        self.on_terminal(|t| lines = t.paste(&text, sure));
        self.terminals.borrow_mut().held = lines.map(|n| (self.folder(), text, n));
        self.on_terminal(|_| {});
    }

    /// The window goes away by itself, and a program can still be at work in a terminal.
    fn leave_terminals(&self, to: &Rc<Self>) {
        let mine = std::mem::take(&mut self.terminals.borrow_mut().all);
        let mut said = vec![];
        for (folder, t) in mine.into_iter().filter(|(_, t)| !t.of.ended()) {
            let theirs = &mut to.terminals.borrow_mut().all;
            let name = short_folder(&folder).to_owned();
            if theirs.get(&folder).is_some_and(|t| !t.of.ended()) {
                said.push(format!(
                    "The terminal in {name} ended with the window of its chat, because this window has one there too."
                ));
                continue;
            }
            t.window.store(to.id, Ordering::Release);
            t.told.store(false, Ordering::Release);
            theirs.insert(folder, t);
            said.push(format!("The terminal in {name} goes on in this window."));
        }
        if !said.is_empty() {
            // It can already say something about another window.
            let mut m = to.model.borrow_mut();
            let before = m.problem.take();
            m.problem = Some(before.into_iter().chain(said.iter().cloned()).collect::<Vec<_>>().join("\n"));
        }
    }

    fn show_terminal(&self, w: &Main) {
        if w.get_dock() != "terminal" {
            return;
        }
        let folder = self.folder();
        let mut all = self.terminals.borrow_mut();
        let all = &mut *all;
        w.set_term_may_start(!folder.is_empty());
        let trouble = all.trouble.as_ref().filter(|(f, _)| *f == folder).map(|(_, why)| why.as_str());
        let lines = all.held.as_ref().filter(|(f, ..)| *f == folder).map_or(0, |(.., n)| *n);
        w.set_term_lines(i32::try_from(lines).unwrap_or(i32::MAX));
        let Some(t) = all.all.get(&folder) else {
            w.set_term_open(false);
            let none = if folder.is_empty() { "Choose a folder for this chat first." } else { "" };
            return w.set_term_trouble(trouble.unwrap_or(none).into());
        };
        t.told.store(false, Ordering::Release);
        let t = &t.of;
        w.set_term_open(true);
        w.set_term_ended(t.ended());
        w.set_term_trouble(trouble.unwrap_or_default().into());
        // The room can have changed while another one was shown.
        t.resize((w.get_term_fit_rows().max(0) as u16, w.get_term_fit_cols().max(0) as u16));
        let (row, col) = t.cursor().map_or((0, -1), |(r, c)| (i32::from(r), i32::from(c)));
        w.set_term_cursor_row(row);
        w.set_term_cursor_col(col);
        w.set_term_words(t.with(|s| s.contents()).into());
        let dark = w.global::<ui::Look>().get_dark();
        let rows = t.rows();
        if all.shown.0 != folder || all.shown.1 != dark || all.rows.len() != rows.len() {
            all.shown = (folder, dark);
            all.drawn.set_vec(rows.iter().map(|r| pieces(r, dark)).collect::<Vec<_>>());
        } else {
            for (i, r) in rows.iter().enumerate().filter(|(i, r)| all.rows[*i] != **r) {
                all.drawn.set_row_data(i, pieces(r, dark));
            }
        }
        all.rows = rows;
    }

    fn copy(self: &Rc<Self>, text: String) {
        if let Err(e) = arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
            self.model.borrow_mut().problem = Some(format!("The text could not be copied: {e}"));
            self.refresh();
        }
    }

    /// Does something with the files that are shown.
    fn on_files(self: &Rc<Self>, f: impl FnOnce(&mut Browse)) {
        {
            let mut files = self.files.borrow_mut();
            let folder = files.folder.clone();
            if let Some(b) = files.all.get_mut(&folder) {
                f(b);
            }
        }
        self.work();
        if let Some(w) = self.window.upgrade() {
            self.show_files(&w);
        }
    }

    /// Passes on what is to be done with the disk.
    fn work(&self) {
        let mut files = self.files.borrow_mut();
        let jobs: Vec<_> = files.all.values_mut().flat_map(|b| std::mem::take(&mut b.out)).collect();
        if jobs.is_empty() {
            return;
        }
        let id = self.id;
        let (send, _) = files.work.get_or_insert_with(|| {
            let (send, jobs) = channel();
            let (tell, done) = channel();
            // It ends with the window.
            std::thread::spawn(move || {
                for job in jobs {
                    if tell.send(browse::work(job)).is_err() {
                        return;
                    }
                    let _ = slint::invoke_from_event_loop(move || {
                        window(id).iter().for_each(|a| a.on_files(|_| {}));
                    });
                }
            });
            (send, done)
        });
        jobs.into_iter().for_each(|j| drop(send.send(j)));
    }

    /// Takes in what was done. With a time, waits that long for one more.
    fn worked(&self, wait: Option<Duration>) -> bool {
        let mut files = self.files.borrow_mut();
        let Files { all, work: Some((_, done)), .. } = &mut *files else { return false };
        let first = wait.and_then(|t| done.recv_timeout(t).ok());
        let any = first.is_some();
        for d in first.into_iter().chain(done.try_iter()) {
            if let Some(b) = all.get_mut(d.folder()) {
                b.done(d);
            }
        }
        any
    }

    /// Before the window closes. Returns false if the person should know first that edits would be lost.
    fn save_files(self: &Rc<Self>) -> bool {
        let unsaved = self.unsaved_files();
        if unsaved.is_empty() || self.warned.replace(true) {
            return true;
        }
        self.model.borrow_mut().problem = Some(format!(
            "Your edits are not saved in {}. Close the window again to lose them.",
            unsaved.join(", ")
        ));
        self.refresh();
        false
    }

    /// Can a press on "End chats" be meant? Not right after the bars above the chat have moved.
    fn may_end(&self, m: &Model) -> bool {
        let says = format!("{:?} {} {}", m.problem, self.link.borrow(), self.older.borrow());
        let mut bars = self.bars.borrow_mut();
        if bars.0 != says {
            *bars = (says, Some(Instant::now()));
        }
        !ENDING.load(Ordering::Acquire) && bars.1.is_some_and(|t| t.elapsed() >= SETTLE)
    }

    /// Before a restart. Returns false if the person should know first that something would be lost.
    fn may_restart(self: &Rc<Self>) -> bool {
        let mut lost = vec![];
        let files = self.unsaved_files();
        if !files.is_empty() {
            lost.push(format!("deletes your edits in {}", files.join(", ")));
        }
        if self.model.borrow().has_unsent() {
            lost.push("deletes what you wrote and have not sent".into());
        }
        if self.terminals.borrow().all.values().any(|t| !t.of.ended()) {
            lost.push("ends what runs in the terminal".into());
        }
        let busy = |c: &Chat| c.starting || (c.thread.is_some() && c.status != Status::Idle);
        if self.model.borrow().chats.iter().any(busy) {
            // It goes on, unless the new version cannot talk to the background process.
            lost.push("may end what Claude is doing".into());
        }
        if lost.is_empty() {
            return true;
        }
        let what = lost.join(" and ");
        // A press long after the question is not an answer to it. It may be about something else by then.
        let asked = self.told_restart.replace(Some((Instant::now(), what.clone())));
        if asked.is_some_and(|(t, about)| about == what && t.elapsed() < Duration::from_secs(30)) {
            return true;
        }
        self.model.borrow_mut().problem =
            Some(format!("A restart {what}. Press \"Restart to update\" again to go on."));
        self.refresh();
        false
    }

    /// Saves what was typed and waits for it. Returns the names of files where that did not work.
    fn unsaved_files(self: &Rc<Self>) -> Vec<String> {
        self.keep.stop();
        self.on_files(Browse::save);
        let until = Instant::now() + Duration::from_secs(3);
        while self.files.borrow().all.values().any(Browse::busy) {
            if !self.worked(Some(until.saturating_duration_since(Instant::now()))) {
                break;
            }
            self.work();
        }
        let files = self.files.borrow();
        files.all.values().flat_map(Browse::unsaved).map(|f| short_folder(f).to_owned()).collect()
    }

    /// The window goes away by itself, so another one takes over what could not be saved, and the terminals.
    fn leave_files(self: &Rc<Self>) {
        let unsaved = self.unsaved_files();
        let all = windows();
        let others = || all.iter().filter(|a| a.id != self.id && !a.closed.get());
        let Some(to) = others().find(|a| !a.solo).or(others().next()) else { return };
        self.leave_terminals(to);
        if unsaved.is_empty() {
            return to.refresh();
        }
        let mut lost = vec![];
        for (folder, b) in std::mem::take(&mut self.files.borrow_mut().all) {
            let mut files = to.files.borrow_mut();
            lost.extend(files.all.entry(folder.clone()).or_insert_with(|| Browse::new(&folder)).adopt(b));
        }
        let names = unsaved.join(", ");
        let mut problem = format!("Your edits are not saved in {names}. Open it in the panel with files.");
        if !lost.is_empty() {
            let lost = lost.iter().map(|f| short_folder(f)).collect::<Vec<_>>().join(", ");
            problem = format!("{problem}\nThis window had other edits in {lost}, so the ones from the window that closed are gone.");
        }
        let said = to.model.borrow_mut().problem.take();
        to.model.borrow_mut().problem =
            Some(said.into_iter().chain([problem]).collect::<Vec<_>>().join("\n"));
        to.warned.set(false);
        to.refresh();
    }

    fn file_at(&self, path: &str) -> PathBuf {
        path.split('/').fold(PathBuf::from(&self.files.borrow().folder), |at, part| at.join(part))
    }

    #[cfg(windows)]
    fn reveal(self: &Rc<Self>, path: &str) {
        use std::os::windows::process::CommandExt;
        let system = std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
        // It reads its own command line. A name cannot have a quotation mark.
        let of = format!("/select,\"{}\"", self.file_at(path).display());
        if let Err(e) = std::process::Command::new(system.join("explorer.exe")).raw_arg(of).spawn() {
            self.model.borrow_mut().problem = Some(format!("Explorer could not be opened: {e}"));
            self.refresh();
        }
    }
    #[cfg(target_os = "macos")]
    fn reveal(self: &Rc<Self>, path: &str) {
        // The path starts with a slash, so it cannot be taken for an option.
        let of = self.file_at(path);
        if let Err(e) = std::process::Command::new("/usr/bin/open").arg("-R").arg(of).spawn() {
            self.model.borrow_mut().problem = Some(format!("Finder could not be opened: {e}"));
            self.refresh();
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    fn reveal(&self, _: &str) {}

    /// The panel with the files of the chat that the person used last.
    fn show_files(self: &Rc<Self>, w: &Main) {
        self.worked(None);
        // Saving can go on with what was typed meanwhile.
        self.work();
        if w.get_dock() != "files" {
            return self.watch.stop();
        }
        let folder = self.model.borrow().chat().map(|c| c.folder.trim().to_owned()).unwrap_or_default();
        let mut files = self.files.borrow_mut();
        let files = &mut *files;
        let begins = !self.watch.running();
        if files.folder != folder || begins {
            if let Some(b) = files.all.get_mut(&files.folder).filter(|_| files.folder != folder) {
                b.save();
                b.search("");
            }
            files.folder.clone_from(&folder);
            w.set_files_folder(folder.as_str().into());
            if !folder.is_empty() {
                files.all.entry(folder.clone()).or_insert_with(|| Browse::new(&folder)).look();
            }
            let app = Rc::downgrade(self);
            self.watch.start(slint::TimerMode::Repeated, Duration::from_secs(2), move || {
                if let Some(a) = app.upgrade() {
                    a.on_files(Browse::look);
                }
            });
            let app = Rc::downgrade(self);
            // Not from in here, where the files are in use.
            Timer::single_shot(Duration::ZERO, move || app.upgrade().iter().for_each(|a| a.work()));
        }
        let Some(b) = files.all.get(&folder) else {
            same_or_set(&w.get_files(), vec![], |v| w.set_files(v));
            w.set_file(FileShown::default());
            files.given = None;
            w.set_files_loading(false);
            return w.set_files_nothing("Choose a folder for this chat first.".into());
        };
        let found = !b.words.trim().is_empty();
        let lines: Vec<_> = b
            .lines()
            .into_iter()
            .map(|l| FileLine {
                place: if found {
                    l.path.strip_suffix(&l.name).unwrap_or_default().trim_end_matches('/')
                } else {
                    ""
                }
                .into(),
                depth: l.depth as i32,
                folder: l.kind == browse::Kind::Folder,
                link: l.kind == browse::Kind::Link,
                open: l.open,
                unsaved: l.unsaved,
                path: l.path.into(),
                name: l.name.into(),
            })
            .collect();
        w.set_files_loading(b.state().is_none() || (b.searching() && lines.is_empty()));
        w.set_files_nothing(match b.state() {
            Some(Err(e)) => format!("This folder cannot be shown: {e}").into(),
            _ if !lines.is_empty() => SharedString::new(),
            _ if found => "No files found".into(),
            _ => "This folder is empty".into(),
        });
        same_or_set(&w.get_files(), lines, |v| w.set_files(v));
        let Some(f) = &b.file else {
            files.given = None;
            return w.set_file(FileShown::default());
        };
        let given = Some((format!("{folder}/{}", f.path), b.given));
        let old = w.get_file();
        let new = files.given != given;
        let count = f.text.matches('\n').count() + 1;
        let shown = FileShown {
            path: f.path.as_str().into(),
            name: f.name().into(),
            place: f.path.strip_suffix(f.name()).unwrap_or_default().trim_end_matches('/').into(),
            loading: f.shown == Seen::Loading,
            not: if let Seen::Not(why) = &f.shown { why.as_str().into() } else { SharedString::new() },
            is_picture: matches!(f.shown, Seen::Picture(..)),
            picture: match &f.shown {
                Seen::Picture(w, h, p) if new => {
                    slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(p, *w, *h))
                }
                _ => old.picture,
            },
            may_edit: f.may_edit,
            numbers: if files.lines == count && !old.numbers.is_empty() {
                old.numbers
            } else {
                (1..=count).map(|n| format!("{n}\n")).collect::<String>().into()
            },
            warning: f.warning().unwrap_or_default().into(),
        };
        files.lines = count;
        if new {
            // Another file begins at its top. The same one stays where it is.
            let other = files.given.as_ref().map(|g| &g.0) != given.as_ref().map(|g| &g.0);
            files.given = given;
            w.set_file_text(f.text.as_str().into());
            if other {
                w.invoke_file_to_top();
            }
        }
        w.set_file(shown);
    }

    #[cfg(any(windows, target_os = "macos"))]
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
    #[cfg(not(any(windows, target_os = "macos")))]
    fn browse(&self) {}

    #[cfg(any(windows, target_os = "macos"))]
    fn add_files(self: &Rc<Self>) {
        let app = Rc::clone(self);
        let Some((id, from)) = self.model.borrow().chat().map(|c| (c.id, c.folder.clone())) else { return };
        let _ = slint::spawn_local(async move {
            if let Some(all) = rfd::AsyncFileDialog::new().set_directory(from).pick_files().await {
                app.attach_to(id, all.iter().map(|f| f.path().to_owned()).collect());
            }
        });
    }
    #[cfg(not(any(windows, target_os = "macos")))]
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
        self.take_keys();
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
                let mut all = files::names(Path::new(&folder));
                all.retain(|f| files::may_attach(f));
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
            set_draft(&w, self.at(), &text);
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
        if let Some(a) = windows().into_iter().find(|a| a.only.get() == Some(saved) && !a.closed.get()) {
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
        let to = if !self.solo { Some(self) } else { open.clone().find(|a| !a.solo) };
        if let Some(a) = to {
            if a.id != self.id {
                a.to_front();
            }
            a.take_keys();
            if let Some(w) = a.window.upgrade() {
                w.invoke_show_chat(format!("saved/{saved}").into());
            }
        } else if let Some(a) = open.find(|a| a.only.get() == Some(saved)) {
            a.to_front();
        } else {
            let id = self.model.borrow().chats.iter().find(|c| c.saved == Some(saved)).map(|c| c.id);
            id.into_iter().for_each(|id| self.open_own(id));
        }
    }

    fn to_front(self: &Rc<Self>) {
        let Some(w) = self.window.upgrade() else { return };
        w.window().with_winit_window(|w| {
            w.set_minimized(false);
            w.focus_window();
        });
        // Until now it can have been behind another window, so a press may be meant for that one.
        self.model.borrow_mut().uncovered(Instant::now());
        self.refresh();
    }

    /// The same, to answer something in the chat. What is typed next is not for a page beside it.
    fn to_box(self: &Rc<Self>) {
        self.to_front();
        if let Some(w) = self.window.upgrade().filter(|_| self.take_keys()) {
            w.invoke_focus_box();
        }
    }

    fn has_focus(&self) -> bool {
        #[cfg(windows)]
        if self.web.page.borrow().as_ref().is_some_and(proven_browser::Page::in_use) {
            return true;
        }
        self.window.upgrade().and_then(|w| w.window().with_winit_window(|w| w.has_focus())) == Some(true)
    }

    /// The person closed the window. Others may still be open.
    fn close(&self) {
        self.closed.set(true);
        #[cfg(windows)]
        drop(self.web.page.take());
        self.post();
        let id = self.id;
        // Not while the window itself is telling about it.
        Timer::single_shot(Duration::ZERO, move || window(id).iter().for_each(|a| a.leave()));
    }

    /// Lets go of a closed window, once nothing that the person confirmed is under way.
    fn leave(&self) {
        // The last one is left to `finish`, which waits.
        let others: Vec<_> = windows().into_iter().filter(|a| !a.closed.get()).collect();
        let busy = self.sender.borrow().is_some() && self.model.borrow_mut().closing();
        if others.is_empty() || busy {
            return;
        }
        self.model.borrow_mut().leave_drafts();
        self.pass_on(&others);
        self.forget_unsent();
        self.sender.take();
        let gone = OPEN
            .with_borrow_mut(|all| all.iter().position(|(_, a)| a.id == self.id).map(|at| all.remove(at)));
        drop(gone);
        // The list of chats may be gone with it.
        others.iter().for_each(|a| a.refresh());
    }

    /// Tells the other windows what the background process does not.
    fn pass_on(&self, others: &[Rc<Self>]) {
        let tell = std::mem::take(&mut self.model.borrow_mut().tell);
        for t in tell {
            // What can only be used once goes to one window: the one for that chat, or the main one.
            let own = |chat| others.iter().find(|a| a.only.get() == Some(chat));
            let main = || others.iter().find(|a| !a.solo).or(others.first());
            let to: Vec<_> = match t {
                Tell::Draft { chat, .. } => own(chat).or_else(main).into_iter().collect(),
                Tell::Problem(_) => main().into_iter().collect(),
                _ => others.iter().collect(),
            };
            to.into_iter().for_each(|a| a.model.borrow_mut().told(t.clone(), Instant::now()));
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
        // The newest news is that it will not leave yet.
        let mut refused = false;
        {
            let mut m = self.model.borrow_mut();
            for n in self.news.try_iter() {
                match n {
                    News::Connected(s, process, old) => {
                        self.older.borrow_mut().clear();
                        self.old.set(old && !self.left.get());
                        self.leaving.set(None);
                        // Only what was said about the connection. A request may have been refused meanwhile.
                        let lost = self.lost.take();
                        if m.problem.as_ref() == Some(&lost) {
                            m.problem = None;
                        }
                        *self.sender.borrow_mut() = Some(s);
                        m.connect(process);
                    }
                    News::Lost(why, older) => {
                        self.sender.take();
                        m.disconnect();
                        if self.leaving.take().is_some() {
                            self.left.set(true);
                            continue;
                        }
                        *self.older.borrow_mut() = if older { why.clone() } else { String::new() };
                        if older {
                            continue;
                        }
                        // Not again and again, after the person has closed it.
                        if *self.lost.borrow() != why {
                            m.problem = Some(why.clone());
                            *self.lost.borrow_mut() = why;
                        }
                    }
                    News::Message(message) => {
                        refused = matches!(&message, Message::Answer { id, result: Err(_) } if self.leaving.get() == Some(*id));
                        if refused {
                            self.leaving.set(None);
                        }
                        m.receive(message, now);
                    }
                }
            }
        }
        if self.closed.get() {
            self.forget_notifications();
            self.post();
            return self.leave();
        }
        self.post();
        // The last chat from before an update has ended, so the new background process can take over. If
        // the answer is no, the next news asks again.
        // After one more update this window could not start the next one, so then it stays until the restart.
        // Another window may be about to start a chat.
        let rest = || self.model.borrow().at_rest() && windows().iter().all(|a| a.model.borrow().at_rest());
        let may = || !update_loop::programs().is_some_and(|p| update_loop::replaced(&p));
        if self.old.get() && !refused && self.leaving.get().is_none() && rest() && may() {
            let asked = self.sender.borrow().as_ref().and_then(|s| s.send(Request::Quit {}).ok());
            self.leaving.set(asked);
        }
        // Words that come back must be in the box before the next key is typed into it.
        let waits = {
            let m = self.model.borrow();
            m.shown().iter().zip(&self.places).any(|(c, p)| {
                let s = p.shown.borrow();
                s.chat == Some(c.id) && s.given_back != c.given_back
            })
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
        if !self.model.borrow().tell.is_empty() {
            let others: Vec<_> =
                windows().into_iter().filter(|a| a.id != self.id && !a.closed.get()).collect();
            self.pass_on(&others);
            others.iter().for_each(|a| a.refresh());
        }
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
            current: Some(c.id) == m.selected || Some(c.id) == m.beside,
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
        w.set_no_picture(prefs.no_picture);
        let today = proven_link::today();
        let hanging = w.get_page() == "pictures";
        let all = if hanging { m.pictures.all(today) } else { vec![] };
        self.studio.show(&w, m.pictures.of(today).filter(|_| !prefs.no_picture), all, hanging);
        w.set_manual_updates(prefs.manual_updates);
        w.set_older(self.older.borrow().as_str().into());
        let ends = self.may_end(&m);
        w.set_ending(!ends);
        if !ends && !self.older.borrow().is_empty() {
            let app = Rc::downgrade(self);
            Timer::single_shot(Duration::from_millis(150), move || refresh(&app));
        }
        UPDATE.with_borrow(|(stage, ask)| {
            w.set_updates(ask.is_some());
            w.set_update_says(stage.says().into());
            w.set_update_busy(stage.busy());
            w.set_update_ready(stage.ready());
        });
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
        if self.solo {
            if c.fresh() {
                // Its chat was deleted or archived, so there is nothing left to show.
                let _ = w.hide();
                drop((m, prefs));
                // First, so that two windows that go away together do not hand it to each other for ever.
                self.close();
                return self.leave_files();
            }
            self.only.set(c.saved.or(self.only.get()));
            w.set_window_title(c.title().into());
            w.set_orphan(windows().iter().all(|a| a.solo || a.closed.get()));
        }

        w.set_notes_heading(
            m.notes
                .folder()
                .map(|f| format!("Shared notes in {}", short_folder(f)))
                .unwrap_or_default()
                .into(),
        );
        w.set_nothing_found(m.searched && m.found.is_empty());
        w.set_may_add(DIALOGS);
        w.set_may_reveal(DIALOGS);
        let known = m.trusted.iter().take(8).map(|f| Choice {
            id: f.into(),
            text: short_folder(f).into(),
            hint: f.into(),
            on: *f == c.folder,
            off: false,
            above: SharedString::new(),
        });
        let browse =
            DIALOGS.then(|| Choice { id: "browse".into(), text: "Open folder".into(), ..Choice::default() });
        same_or_set(&w.get_folders(), known.chain(browse).collect(), |v| w.set_folders(v));
        let (model, effort) = (model_of(c), Model::effort_of(c));
        let (may_model, may_effort) = (m.may_choose_model(), m.may_choose_effort());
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
        let mode = m.mode_of(c);
        let modes = MODES.iter().map(|(m, id, name, hint)| Choice {
            id: (*id).into(),
            text: (*name).into(),
            hint: (*hint).into(),
            on: *m == mode,
            off: false,
            above: SharedString::new(),
        });
        same_or_set(&w.get_modes(), modes.collect(), |v| w.set_modes(v));
        let now = Instant::now();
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
        let shown = m.shown();
        let settling = |c: &&Chat| {
            (c.look.is_some() && !m.may_trust_in(c, now)) || (!c.cards.is_empty() && !m.may_allow_in(c, now))
        };
        if m.connected
            && ((m.stopped && !may_resume)
                || deleting == Some(false)
                || notes_settle
                || shown.iter().any(settling))
        {
            let app = Rc::downgrade(self);
            self.settle
                .start(slint::TimerMode::SingleShot, Duration::from_millis(150), move || refresh(&app));
        }
        self.show_changes(&w, c);
        w.set_split(shown.len() > 1);
        let at = self.at();
        w.set_at(at);
        let (mut names_gone, mut to_ends) = (false, vec![]);
        for (which, (c, place)) in shown.iter().zip(&self.places).enumerate() {
            let which = which as i32;
            let old = if which == 0 { w.get_first() } else { w.get_second() };
            let pane = pane(&m, c, &prefs, &old, now);
            if which == 0 {
                w.set_first(pane);
            } else {
                w.set_second(pane);
            }
            let given_back = {
                let s = place.shown.borrow();
                s.chat != Some(c.id) || s.given_back != c.given_back
            };
            if show(place, &m, c, prefs.view) && place.follow.get() {
                to_ends.push(which);
            }
            if given_back {
                set_draft(&w, which, &c.draft);
                // Names belong to what was being typed. The box says so again when something is.
                if which == at {
                    self.names.borrow_mut().text.clear();
                    names_gone = true;
                }
            }
        }
        if shown.len() == 1 {
            // Nothing stays behind that would come up again for a moment.
            let right = &self.places[1];
            if right.shown.take().chat.is_some() {
                right.rows.set_vec(Vec::new());
                w.set_second(Pane::default());
            }
        }
        drop(shown);
        drop((m, prefs));
        self.show_files(&w);
        self.show_terminal(&w);
        if names_gone {
            self.show_names(&w, vec![]);
        }
        to_ends.into_iter().for_each(|which| self.to_end(which));
    }

    /// Where the chat is that the person used last: 0 on the left, 1 on the right.
    fn at(&self) -> i32 {
        i32::from(self.model.borrow().on_right)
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
        if self.solo && all.iter().any(|a| !a.solo && !a.closed.get()) {
            return;
        }
        // It sees that chat now, in the window for it or in the one with the list.
        let seen: Vec<_> = all.iter().filter(|a| a.has_focus()).map(|a| a.only.get()).collect();
        if seen.contains(&None) {
            return;
        }
        let m = self.model.borrow();
        for c in &m.chats {
            if c.saved.is_some_and(|s| seen.contains(&Some(s))) || (self.solo && c.saved != self.only.get()) {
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
            let (id, saved, here) = (c.id, c.saved, self.id);
            // Windows may not allow notifications. The sidebar says the same.
            let _ = notify::notify(&tag(id, c.saved), &c.title(), text, move || {
                let _ = slint::invoke_from_event_loop(move || {
                    // The window that told about it may be closed.
                    let own = || windows().into_iter().find(|a| a.solo && a.only.get() == saved);
                    match window(here).filter(|a| !a.closed.get()) {
                        Some(a) => a.come_to(id),
                        None => own().filter(|a| !a.closed.get()).iter().for_each(App::to_box),
                    }
                });
            });
        }
    }

    /// The person pressed a notification about this chat.
    fn come_to(self: &Rc<Self>, id: u64) {
        let chat = self.model.borrow().chats.iter().find(|c| c.id == id).map(|c| c.saved);
        let Some(saved) = chat else { return self.to_box() };
        // It may have a window of its own.
        if let Some(a) = windows().iter().find(|a| a.solo && a.only.get() == saved && !a.closed.get()) {
            return a.to_box();
        }
        self.to_front();
        self.take_keys();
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

    /// The person went to a chat or said something in it.
    fn go_to_end(self: &Rc<Self>) {
        let at = self.at();
        self.places[at as usize].follow.set(true);
        self.refresh();
        self.to_end(at);
    }

    /// The same in every chat on the screen, because the places changed.
    fn to_ends(self: &Rc<Self>) {
        for (which, p) in self.places.iter().enumerate() {
            p.follow.set(true);
            self.to_end(which as i32);
        }
    }

    /// Goes to the end of the conversation in this place. The list only learns how tall new rows are by
    /// drawing them, so this is done again a few times.
    fn to_end(self: &Rc<Self>, which: i32) {
        let Some(place) = self.places.get(which as usize) else { return };
        let app = Rc::downgrade(self);
        let left = Cell::new(6);
        place.end.start(slint::TimerMode::Repeated, Duration::from_millis(25), move || {
            let Some(app) = app.upgrade() else { return };
            left.set(left.get() - 1);
            if let Some(w) = app.window.upgrade() {
                w.invoke_to_end(which);
            }
            if left.get() == 0 {
                app.places[which as usize].end.stop();
            }
        });
        if let Some(w) = self.window.upgrade() {
            w.invoke_to_end(which);
        }
    }
}

/// Brings the rows up to date. Returns whether any changed.
fn show(place: &Place, m: &Model, c: &Chat, view: View) -> bool {
    let (rows_here, mut s) = (&place.rows, place.shown.borrow_mut());
    if s.chat != Some(c.id) || s.view != view {
        *s = Shown { chat: Some(c.id), view, ..Shown::default() };
        rows_here.set_vec(Vec::new());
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
                rows_here.insert(at + j, row.clone());
            } else if rows_here.row_data(at + j).as_ref() != Some(row) {
                rows_here.set_row_data(at + j, row.clone());
            }
        }
        for _ in new.len()..had {
            rows_here.remove(at + new.len());
        }
        at += new.len();
        if i < s.items.len() {
            s.items[i] = (item.clone(), other, new.len());
        } else {
            s.items.push((item.clone(), other, new.len()));
        }
    }
    s.items.truncate(c.items.len());
    while rows_here.row_count() > at {
        rows_here.remove(at);
        changed = true;
    }
    changed
}

/// The name of the model that the person chose. What a chat from an earlier time runs with is not known here.
fn model_of(c: &Chat) -> Option<&str> {
    c.model.as_deref().or((c.fresh() || c.usual).then_some(USUAL))
}

/// Everything that the window shows about this chat. Lists that are the same as in `old` are taken from there.
fn pane(m: &Model, c: &Chat, prefs: &Prefs, old: &Pane, now: Instant) -> Pane {
    fn same_or<T: Clone + PartialEq + 'static>(old: &ModelRc<T>, new: Vec<T>) -> ModelRc<T> {
        let mut list = old.clone();
        same_or_set(old, new, |v| list = v);
        list
    }
    let known = |list: &[u64]| c.saved.is_some_and(|s| list.contains(&s));
    // The chat that started this one, if it is still there.
    let main = m.chats.iter().find(|o| o.saved.map(Team::StartedBy) == Some(c.team));
    let model = MODELS.iter().find(|(id, ..)| Some(*id) == model_of(c)).map_or("Model", |(_, name, _)| name);
    let effort = Model::effort_of(c);
    let effort = EFFORTS.iter().find(|(e, _)| Some(*e) == effort);
    let context = c.context.map(|c| Used {
        name: "Conversation".into(),
        part: usage::part(c),
        text: usage::context(c).into(),
    });
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let limits = m.limits.iter().filter_map(|(span, l)| {
        let (name, text) = (usage::name(*span).into(), usage::limit(*l, time)?.into());
        Some(Used { name, part: l.percent as f32 / 100.0, text })
    });
    let mode = m.mode_of(c);
    let files = changes::files(&c.items);
    let (added, removed) =
        files.iter().fold((0_u64, 0_u64), |(a, r), f| (a + u64::from(f.added), r + u64::from(f.removed)));
    let mut p = Pane {
        chat: c.id.to_string().into(),
        heading: c.title().into(),
        status: match status(c) {
            _ if !m.connected => "Connecting".into(),
            // Nothing to say about a chat that waits for the person's next message.
            "Ready" => SharedString::new(),
            s => s.into(),
        },
        working: matches!(c.status, Status::Working | Status::Waiting) && c.thread.is_some(),
        running: c.thread.is_some(),
        choosing: c.fresh(),
        project: c.team == Team::Main,
        project_hint: project_hint(mode).into(),
        main_chat: main.map(|m| m.id.to_string()).unwrap_or_default().into(),
        main_title: main.map(Chat::title).unwrap_or_default().into(),
        folder: c.folder.trim().into(),
        folder_name: short_folder(c.folder.trim()).into(),
        files: same_or(&old.files, c.files.iter().map(|f| files::label(f).into()).collect()),
        model_name: effort.map_or(model.into(), |(_, e)| format!("{model}, {e}").into()),
        may_model: m.may_choose_model_of(c),
        may_effort: m.may_choose_mode_of(c),
        usage: same_or(&old.usage, context.into_iter().chain(limits).collect()),
        mode_name: MODES.iter().find(|m| m.0 == mode).map_or("", |m| m.2).into(),
        may_mode: m.may_choose_mode_of(c),
        cards: c.cards.len() as i32,
        may_allow: m.may_allow_in(c, now),
        may_trust: m.may_trust_in(c, now),
        saved: c.saved.is_some(),
        pinned: known(&prefs.pins),
        archived: known(&prefs.archived),
        can_delete: m.connected && c.may_delete(),
        has_notes: !c.fresh(),
        chat_notes_waiting: m.notes_waiting.get(&c.folder).map_or(0, |n| *n as i32),
        changed: !files.is_empty(),
        changed_lines: format!("+{added} \u{2212}{removed}").into(),
        earlier: matches!(c.items.first(), Some(Item::Earlier(_))),
        finished: c.finished.is_some_and(|t| now.saturating_duration_since(t) < STROKE),
        ..Pane::default()
    };
    if let Some(l) = &c.look {
        p.asking = true;
        p.ask_folder = l.folder.as_str().into();
        p.ask_program = l.program.as_str().into();
        // The numbers show where each of several begins.
        let list = l.findings.iter().enumerate().map(|(i, f)| match l.findings.len() {
            1 => f.clone(),
            _ => format!("{}. {}", i + 1, f.replace('\n', "\n    ")),
        });
        p.findings = list.collect::<Vec<_>>().join("\n").into();
        p.findings_count = l.findings.len() as i32;
        p.ask = format!("{}/{}", c.id, l.seen).into();
    }
    if let Some(card) = c.cards.first() {
        p.card_tool = card.tool.as_str().into();
        p.card_plan = card.plan;
        p.card_details = match card.details.as_str() {
            "" if card.plan => "Claude did not say what the plan is. It may have written it above.".into(),
            details => details.into(),
        };
        p.card = format!("{}/{}", c.thread.unwrap_or_default(), card.card).into();
    }
    p
}

/// A row of a terminal, in the colours that go with the window.
fn pieces(row: &[Run], dark: bool) -> Pieces {
    let paint = |p| match p {
        Paint::Ink => (0, slint::Color::default()),
        Paint::Faint => (1, slint::Color::default()),
        Paint::Page => (2, slint::Color::default()),
        Paint::Number(n) => {
            let (r, g, b) = keys::colour(n, dark);
            (3, slint::Color::from_rgb_u8(r, g, b))
        }
        Paint::Exactly(r, g, b) => (3, slint::Color::from_rgb_u8(r, g, b)),
    };
    let of = row.iter().map(|r| {
        let ((ink, ink_colour), (page, page_colour)) = (paint(r.ink), paint(r.page));
        Piece {
            col: r.col.into(),
            cols: r.cols.into(),
            text: r.text.as_str().into(),
            ink,
            ink_colour,
            page,
            page_colour,
            bold: r.bold,
            underline: r.underline,
        }
    });
    Pieces { of: Rc::new(VecModel::from_iter(of)).into() }
}

fn set_draft(w: &Main, which: i32, text: &str) {
    if which == 0 {
        w.set_first_draft(text.into());
    } else {
        w.set_second_draft(text.into());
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
                // The card below it asks about the plan.
                (None, None) if tool == "ExitPlanMode" => "",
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
                "ExitPlanMode" => "Plan",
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
