//! Web pages in the window, shown by the browser that is part of Windows. Claude has no way in: pages get no
//! connection to this program, and nothing here takes orders from anyone but the person.
#[cfg(windows)]
mod page;
#[cfg(windows)]
pub use page::Page;

/// What there is to tell about the page.
#[derive(Debug, Clone, PartialEq)]
pub enum Told {
    Now(Now),
    /// Nothing can be shown any more.
    Failed(String),
    /// The address was not accepted, and the page is as it was.
    Refused,
    /// The person went on in the page, so the keys are for it.
    Keys,
    /// The person pressed the keys that close the panel.
    Close,
    /// The person pressed the keys that show the terminal.
    Terminal,
    /// The person went on with Tab, past the last thing on the page.
    Leave,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Now {
    pub address: String,
    pub title: String,
    pub back: bool,
    pub forward: bool,
    pub loading: bool,
}

/// The address that the person means. Only pages from the web or from a server on this computer: other kinds
/// open files or start programs.
pub fn address(typed: &str) -> Result<String, &'static str> {
    const WHAT: &str = "Type an address, such as localhost:3000 or example.com.";
    let typed = typed.trim();
    if typed.is_empty() || typed.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return Err(WHAT);
    }
    let lower = typed.to_ascii_lowercase();
    let (given, rest) = match lower.split_once("://") {
        Some(("http" | "https", _)) => (true, typed.split_once("://").map_or("", |(_, r)| r)),
        // It can also be a part of what is asked, as in "localhost/?next=http://a".
        Some((before, _)) if !before.contains(['/', '?', '#']) => {
            return Err("Only addresses that begin with http:// or https:// can be opened here.")
        }
        _ => (false, typed),
    };
    let server = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // A name and a password before it can make an address look like another one.
    if server.contains('@') {
        return Err("An address with a name or password in it cannot be opened here.");
    }
    let after = if server.starts_with('[') { server.find(']').map_or(0, |at| at + 1) } else { 0 };
    let (name, port) = server.split_at(server[after..].find(':').map_or(server.len(), |at| after + at));
    let port = port.strip_prefix(':').map_or(Some(""), |p| (!p.is_empty()).then_some(p));
    let port_fits = port
        .is_some_and(|p| p.is_empty() || p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok());
    let six = name.strip_prefix('[').and_then(|n| n.strip_suffix(']'));
    let six = six.is_some_and(|n| n.parse::<std::net::Ipv6Addr>().is_ok());
    let letters = |c: char| !c.is_ascii() || c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
    let words = || name.strip_suffix('.').unwrap_or(name).split('.');
    if !port_fits || !(six || words().all(|w| !w.is_empty() && w.chars().all(letters))) {
        return Err(WHAT);
    }
    if given {
        return Ok(typed.to_owned());
    }
    let numbers = six || words().count() == 4 && words().all(|w| w.parse::<u8>().is_ok());
    let here = name.eq_ignore_ascii_case("localhost") || name.to_ascii_lowercase().ends_with(".localhost");
    if !here && !numbers && !name.contains('.') {
        return Err(WHAT);
    }
    // Servers on this computer or nearby rarely have a certificate.
    Ok(format!("{}://{typed}", if here || numbers { "http" } else { "https" }))
}
