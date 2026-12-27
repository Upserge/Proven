//! Tells the person something while they look at another window. Only for Windows so far. Elsewhere the
//! window just asks for attention.

/// Shows a notification that replaces the last one about the same chat. A press on it calls `pressed`.
#[cfg(windows)]
pub fn notify(
    chat: u64,
    title: &str,
    text: &str,
    pressed: impl Fn() + Send + 'static,
) -> windows::core::Result<()> {
    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    const APP: &str = "Proven";
    // Without this, Windows does not show notifications of a program that was not installed.
    let about = format!(r"Software\Classes\AppUserModelId\{APP}");
    windows_registry::CURRENT_USER.create(about)?.set_string("DisplayName", APP)?;
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(proven_window::toast::xml(title, text)))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.SetTag(&HSTRING::from(chat.to_string()))?;
    toast.Activated(&TypedEventHandler::new(move |_, _| {
        pressed();
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP))?.Show(&toast)
}

#[cfg(not(windows))]
pub fn notify(
    _chat: u64,
    _title: &str,
    _text: &str,
    _pressed: impl Fn() + Send + 'static,
) -> Result<(), std::convert::Infallible> {
    Ok(())
}
