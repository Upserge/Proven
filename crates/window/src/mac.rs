//! Quitting on a Mac. Command+Q, the Dock and signing out end the app without closing its windows, so that
//! nothing would be saved and nobody would be asked.
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::sel;
use slint::winit_030::winit::event_loop::ActiveEventLoop;
use slint::winit_030::{CustomApplicationHandler, EventResult};

struct Ending;

impl CustomApplicationHandler for Ending {
    /// The app ends right after this, without returning to `run`.
    fn exiting(&mut self, _: &ActiveEventLoop) -> EventResult {
        let (windows, senders) = crate::finish_all();
        drop(senders); // Says goodbye. Threads carry on.
        std::mem::forget(windows); // The system takes them down itself.
        EventResult::Propagate
    }
}

/// `NSTerminateCancel` or `NSTerminateNow`.
unsafe extern "C-unwind" fn may_quit(_: *mut AnyObject, _: Sel, _: *mut AnyObject) -> usize {
    if crate::still_sending() {
        return 0;
    }
    // One window after the other says what it would lose, where the person sees it. Asked again, it lets go.
    let warns = crate::windows().into_iter().find(|a| !a.closed.get() && !a.save_files());
    if let Some(a) = &warns {
        a.to_front();
    }
    usize::from(warns.is_none())
}

/// Before the first window.
pub fn prepare() -> Result<(), String> {
    slint::BackendSelector::new()
        .with_winit_custom_application_handler(Ending)
        .select()
        .map_err(|e| e.to_string())?;
    // winit has no way to answer this, so the answer is added to what it gives the system. Slint does the same.
    let class = AnyClass::get(c"WinitApplicationDelegate").ok_or("The app could not be set up.")?;
    // SAFETY: the function has the arguments and the result that its description says, and that the system
    // expects of it. The class has no method of this name yet, or this does nothing and says so.
    let added = unsafe {
        objc2::ffi::class_addMethod(
            std::ptr::from_ref(class).cast_mut(),
            sel!(applicationShouldTerminate:),
            std::mem::transmute::<
                unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize,
                Imp,
            >(may_quit),
            c"Q@:@".as_ptr(),
        )
    };
    if added.as_bool() {
        Ok(())
    } else {
        Err("The app could not be set up.".into())
    }
}
