use crate::{Now, Told};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::{Rc, Weak};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{Interface, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetFocus, GetKeyState, SetFocus, VK_CONTROL, VK_LBUTTON, VK_MBUTTON, VK_MENU,
    VK_RBUTTON, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsChild};

type Result<T> = windows::core::Result<T>;
type Tell = Rc<dyn Fn(Told)>;

/// A page within a window. It lies on top of what the window draws there.
pub struct Page {
    inner: Rc<RefCell<Inner>>,
    window: HWND,
    tell: Tell,
}

struct Inner {
    /// Comes a while after the page was asked for.
    there: Option<(ICoreWebView2Controller, ICoreWebView2)>,
    /// What was asked for until then.
    go: Option<String>,
    at: RECT,
    shown: bool,
    closed: bool,
    /// It is to get the keys when it is shown.
    wants: bool,
    /// The person went on in it, and has not gone back to the window. Also while another program is in front.
    keys: Rc<Cell<bool>>,
}

fn text(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut out = PWSTR::null();
    match get(&mut out) {
        // It is let go of there.
        Ok(()) => CoTaskMemPWSTR::from(out).to_string(),
        Err(_) => String::new(),
    }
}

fn yes(get: impl FnOnce(*mut BOOL) -> Result<()>) -> bool {
    let mut out = BOOL(0);
    get(&mut out).is_ok() && out.as_bool()
}

fn why(e: &windows::core::Error) -> String {
    // The file that starts it was not found.
    if e.code().0 as u32 == 0x8007_0002 {
        return "Pages are shown with WebView2 from Microsoft, which is not on this computer. It comes with Microsoft Edge.".into();
    }
    format!("The page could not be opened: {}", e.message())
}

impl Page {
    /// `window` is a window of this thread, and `profile` a folder for cookies and the like, apart from those of
    /// the person's own browser. `tell` is called on this thread, at times also from within a call to this.
    pub fn open(window: isize, profile: &Path, tell: impl Fn(Told) + 'static) -> Self {
        let inner = Rc::new(RefCell::new(Inner {
            there: None,
            go: None,
            at: RECT::default(),
            shown: false,
            closed: false,
            wants: false,
            keys: Rc::default(),
        }));
        // Whoever can set these could have the page do what it is told by another program.
        for name in ["BROWSER_EXECUTABLE_FOLDER", "ADDITIONAL_BROWSER_ARGUMENTS", "USER_DATA_FOLDER"] {
            std::env::remove_var(format!("WEBVIEW2_{name}"));
        }
        let tell: Tell = Rc::new(tell);
        let profile = CoTaskMemPWSTR::from(profile.to_string_lossy().as_ref());
        let (weak, told) = (Rc::downgrade(&inner), Rc::clone(&tell));
        let made = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
            if let Err(e) = result.and_then(|()| with_env(window, env, weak, &told)) {
                told(Told::Failed(why(&e)));
            }
            Ok(())
        }));
        // SAFETY: the texts live until it returns, and it keeps the handler by itself.
        let asked = unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                *profile.as_ref().as_pcwstr(),
                None,
                &made,
            )
        };
        if let Err(e) = asked {
            tell(Told::Failed(why(&e)));
        }
        Self { inner, window: HWND(window as *mut _), tell }
    }

    fn there(&self) -> Option<(ICoreWebView2Controller, ICoreWebView2)> {
        // Not held during a call, because that can lead to another one.
        self.inner.borrow().there.clone()
    }

    /// Where it is in the window, in the dots of the screen, and whether it is shown.
    pub fn place(&self, x: i32, y: i32, width: i32, height: i32, shown: bool) {
        let at = RECT { left: x, top: y, right: x + width.max(0), bottom: y + height.max(0) };
        let old = {
            let mut i = self.inner.borrow_mut();
            // Whoever hides it goes on elsewhere.
            i.wants &= shown;
            (std::mem::replace(&mut i.at, at), std::mem::replace(&mut i.shown, shown))
        };
        if let Some((c, _)) = self.there().filter(|_| old != (at, shown)) {
            // SAFETY: calls to an object that is alive, on its thread.
            unsafe {
                let _ = c.SetBounds(at);
                let _ = c.SetIsVisible(shown);
            }
        }
        self.give_keys();
    }

    /// The window was moved, which matters to lists that open on a page.
    pub fn moved(&self) {
        if let Some((c, _)) = self.there() {
            // SAFETY: as above.
            let _ = unsafe { c.NotifyParentWindowPositionChanged() };
        }
    }

    /// `address` comes from [`crate::address`].
    pub fn go(&self, address: &str) {
        match self.there() {
            Some((_, w)) => navigate(&w, address, &self.tell),
            None => self.inner.borrow_mut().go = Some(address.to_owned()),
        }
    }

    pub fn back(&self) {
        // SAFETY: as above, and in the ones that follow.
        self.there().map(|(_, w)| unsafe { w.GoBack() });
    }

    pub fn forward(&self) {
        self.there().map(|(_, w)| unsafe { w.GoForward() });
    }

    pub fn reload(&self) {
        self.there().map(|(_, w)| unsafe { w.Reload() });
    }

    pub fn stop(&self) {
        self.there().map(|(_, w)| unsafe { w.Stop() });
    }

    /// The keys are for the page, as soon as it is shown.
    pub fn focus(&self) {
        self.inner.borrow_mut().wants = true;
        self.give_keys();
    }

    fn give_keys(&self) {
        let Some((c, _)) = self.there() else { return };
        let now = {
            let mut i = self.inner.borrow_mut();
            i.shown && std::mem::take(&mut i.wants)
        };
        if now {
            // SAFETY: as above.
            let _ = unsafe { c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
        }
    }

    /// The window is in front again. If the person was in the page, they still are, unless they came back by
    /// pressing something: then the window finds out what for.
    pub fn come_back(&self) {
        // SAFETY: only asks.
        let pressed =
            [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|b| unsafe { GetAsyncKeyState(b.0.into()) } < 0);
        if self.has_keys() && !pressed {
            self.focus();
        }
    }

    /// The window lost the keys. Says whether the page has them now, and not another program.
    pub fn entered(&self) -> bool {
        // SAFETY: only asks.
        let here =
            unsafe { GetForegroundWindow() == self.window && IsChild(self.window, GetFocus()).as_bool() };
        let i = self.inner.borrow();
        if here && i.shown {
            i.keys.set(true);
        }
        here && i.shown
    }

    /// The person went on in the page, and has not gone back to the window.
    pub fn has_keys(&self) -> bool {
        self.inner.borrow().keys.get()
    }

    /// For a while: who has the keys.
    pub fn who(&self) -> String {
        // SAFETY: only asks.
        unsafe {
            format!("window={:?} front={:?} focus={:?}", self.window, GetForegroundWindow(), GetFocus())
        }
    }

    /// The same, and the window is in front of other programs.
    pub fn in_use(&self) -> bool {
        // SAFETY: only asks.
        self.has_keys() && unsafe { GetForegroundWindow() } == self.window
    }

    /// The keys are for the window again. It does not take them back by itself when the person presses something.
    pub fn leave(&self) {
        {
            let mut i = self.inner.borrow_mut();
            i.wants = false;
            i.keys.set(false);
        }
        // Another window of this program can be in use, and keeps the keys.
        // SAFETY: a window that is gone is refused.
        unsafe {
            if GetForegroundWindow() == self.window && GetFocus() != self.window {
                let _ = SetFocus(Some(self.window));
            }
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let there = {
            let mut i = self.inner.borrow_mut();
            i.closed = true;
            i.there.take()
        };
        if let Some((c, _)) = there {
            // SAFETY: as above.
            let _ = unsafe { c.Close() };
        }
    }
}

fn navigate(w: &ICoreWebView2, address: &str, tell: &Tell) {
    let address = CoTaskMemPWSTR::from(address);
    // SAFETY: the text lives until it returns.
    if unsafe { w.Navigate(*address.as_ref().as_pcwstr()) }.is_err() {
        tell(Told::Refused);
    }
}

/// Pages from the web, and the empty one that there is before the first.
fn from_web(address: &str) -> bool {
    let is = |start: &str| address.get(..start.len()).is_some_and(|a| a.eq_ignore_ascii_case(start));
    is("https://") || is("http://") || address == "about:blank"
}

fn with_env(
    window: isize,
    env: Option<ICoreWebView2Environment>,
    inner: Weak<RefCell<Inner>>,
    tell: &Tell,
) -> Result<()> {
    let env = env.ok_or_else(windows::core::Error::empty)?;
    if inner.upgrade().is_none_or(|i| i.borrow().closed) {
        return Ok(());
    }
    let tell = Rc::clone(tell);
    let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, c| {
        let done = result.and_then(|()| {
            let c = c.ok_or_else(windows::core::Error::empty)?;
            ready(c, &inner, &tell)
        });
        if let Err(e) = done {
            tell(Told::Failed(why(&e)));
        }
        Ok(())
    }));
    // SAFETY: a window that is gone is refused. It keeps the handler by itself.
    unsafe { env.CreateCoreWebView2Controller(HWND(window as *mut _), &made) }
}

fn ready(c: ICoreWebView2Controller, inner: &Weak<RefCell<Inner>>, tell: &Tell) -> Result<()> {
    // SAFETY, for all of it: calls to objects that are alive, on their thread, with places that outlive them.
    let Some(inner) = inner.upgrade().filter(|i| !i.borrow().closed) else {
        return unsafe { c.Close() };
    };
    let w = unsafe { c.CoreWebView2()? };
    unsafe {
        let s = w.Settings()?;
        // Pages get no way to talk to this program.
        s.SetIsWebMessageEnabled(false)?;
        s.SetAreHostObjectsAllowed(false)?;
        // A file that is dropped on it is not for the page. Where this is too new for WebView2, the page can
        // still not open one.
        if let Ok(c) = c.cast::<ICoreWebView2Controller4>() {
            c.SetAllowExternalDrop(false)?;
        }
    }
    let keys = Rc::clone(&inner.borrow().keys);
    listen(&c, &w, tell, keys)?;
    let (at, shown, go) = {
        let mut i = inner.borrow_mut();
        i.there = Some((c.clone(), w.clone()));
        (i.at, i.shown, i.go.take())
    };
    unsafe {
        c.SetBounds(at)?;
        c.SetIsVisible(shown)?;
        if shown && std::mem::take(&mut inner.borrow_mut().wants) {
            let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
    if let Some(go) = go {
        navigate(&w, &go, tell);
    }
    Ok(())
}

fn listen(c: &ICoreWebView2Controller, w: &ICoreWebView2, tell: &Tell, keys: Rc<Cell<bool>>) -> Result<()> {
    let now = {
        let tell = Rc::clone(tell);
        let loading = Rc::new(std::cell::Cell::new(false));
        Rc::new(move |w: Option<ICoreWebView2>, then: Option<bool>| {
            if let Some(then) = then {
                loading.set(then);
            }
            if let Some(w) = w {
                // SAFETY: as in `ready`.
                let address = text(|out| unsafe { w.Source(out) });
                tell(Told::Now(Now {
                    // What there is before the first page.
                    address: if address == "about:blank" { String::new() } else { address },
                    title: text(|out| unsafe { w.DocumentTitle(out) }),
                    back: yes(|out| unsafe { w.CanGoBack(out) }),
                    forward: yes(|out| unsafe { w.CanGoForward(out) }),
                    loading: loading.get(),
                }));
            }
        })
    };
    let mut token = 0;
    // SAFETY: as in `ready`. The handlers are let go of when the controller is closed.
    unsafe {
        let (n, t) = (Rc::clone(&now), Rc::clone(tell));
        w.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |w, e| {
                if let Some(e) = e.filter(|e| !from_web(&text(|out| e.Uri(out)))) {
                    // It would open a file, or start a program.
                    if yes(|out| e.IsUserInitiated(out)) {
                        t(Told::Refused);
                    }
                    return e.SetCancel(true);
                }
                n(w, Some(true));
                Ok(())
            })),
            &mut token,
        )?;
        let n = Rc::clone(&now);
        w.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |w, _| {
                n(w, Some(false));
                Ok(())
            })),
            &mut token,
        )?;
        let n = Rc::clone(&now);
        w.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |w, _| {
                n(w, None);
                Ok(())
            })),
            &mut token,
        )?;
        let n = Rc::clone(&now);
        w.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |w, _| {
                n(w, None);
                Ok(())
            })),
            &mut token,
        )?;
        w.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |w, _| {
                now(w, None);
                Ok(())
            })),
            &mut token,
        )?;
        // There are no tabs, so a new one opens in place. Only if the person asked for it by pressing something.
        let t = Rc::clone(tell);
        w.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |w, e| {
                let Some((w, e)) = w.zip(e) else { return Ok(()) };
                e.SetHandled(true)?;
                let to = text(|out| e.Uri(out));
                if yes(|out| e.IsUserInitiated(out)) && to != "about:blank" && from_web(&to) {
                    navigate(&w, &to, &t);
                }
                Ok(())
            })),
            &mut token,
        )?;
        // Otherwise Windows would ask whether to start a program. Before this, the page is only stopped above.
        if let Ok(w) = w.cast::<ICoreWebView2_18>() {
            w.add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, e| {
                    e.map_or(Ok(()), |e| e.SetCancel(true))
                })),
                &mut token,
            )?;
        }
        let t = Rc::clone(tell);
        c.add_GotFocus(
            &FocusChangedEventHandler::create(Box::new(move |c, _| {
                // This can come late, when the person has already gone back to the window.
                let mut shown = BOOL(0);
                let mut window = HWND::default();
                if let Some(c) = c {
                    c.IsVisible(&mut shown)?;
                    c.ParentWindow(&mut window)?;
                }
                // It can also come early, before the keys are there: then `entered` finds them.
                if shown.as_bool() && GetFocus() != window {
                    keys.set(true);
                }
                t(Told::Keys);
                Ok(())
            })),
            &mut token,
        )?;
        let t = Rc::clone(tell);
        w.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, e| {
                let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                if let Some(e) = e {
                    e.ProcessFailedKind(&mut kind)?;
                }
                // The others start again by themselves.
                if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                    || kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                {
                    t(Told::Failed("The page has stopped working.".into()));
                }
                Ok(())
            })),
            &mut token,
        )?;
        let t = Rc::clone(tell);
        c.add_MoveFocusRequested(
            &MoveFocusRequestedEventHandler::create(Box::new(move |_, e| {
                t(Told::Leave);
                e.map_or(Ok(()), |e| e.SetHandled(true))
            })),
            &mut token,
        )?;
        let t = Rc::clone(tell);
        c.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, e| {
                let Some(e) = e else { return Ok(()) };
                let (mut kind, mut key) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0);
                e.KeyEventKind(&mut kind)?;
                e.VirtualKey(&mut key)?;
                let held = |key: u16| GetKeyState(i32::from(key)) < 0;
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || !held(VK_CONTROL.0) || held(VK_MENU.0) {
                    return Ok(());
                }
                // B, and the keys that have \ and ` on most keyboards.
                let to = match (key, held(VK_SHIFT.0)) {
                    (0x42, true) | (0xDC, false) => Told::Close,
                    (0xC0, false) => Told::Terminal,
                    _ => return Ok(()),
                };
                e.SetHandled(true)?;
                t(to);
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}
