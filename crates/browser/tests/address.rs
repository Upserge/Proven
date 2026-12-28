//! What the person may type as an address.
use proven_browser::address;

#[test]
fn an_address_is_completed_the_way_the_person_means_it() {
    for (typed, goes) in [
        ("localhost:3000", "http://localhost:3000"),
        (" LOCALHOST ", "http://LOCALHOST"),
        ("app.localhost:80/a?b=http://c", "http://app.localhost:80/a?b=http://c"),
        ("127.0.0.1:8080/x", "http://127.0.0.1:8080/x"),
        ("[::1]:5173", "http://[::1]:5173"),
        ("example.com", "https://example.com"),
        ("example.com/a#b", "https://example.com/a#b"),
        ("bücher.example.", "https://bücher.example."),
        ("http://example.com", "http://example.com"),
        ("HTTPS://intranet/", "HTTPS://intranet/"),
    ] {
        assert_eq!(address(typed).as_deref(), Ok(goes), "{typed}");
    }
}

#[test]
fn what_opens_files_or_programs_or_says_nothing_is_refused() {
    for typed in [
        "",
        "  ",
        "hello",
        "two words.com",
        "file:///C:/Windows",
        "FILE://server/share",
        "javascript:alert(1)",
        "data:text/html,x",
        "ms-settings:about",
        "mailto:a@example.com",
        "edge://settings",
        "C:\\Users",
        "\\\\server\\share",
        "https://",
        "http://:80",
        "localhost:99999",
        "localhost:port",
        "example.com:+80",
        "example.com:",
        "[",
        "[::1",
        "[1.2.3.4]:80",
        "http://%zz",
        "...",
        "a..com",
        "https://example.com@other.com",
        "a\nb.com",
    ] {
        assert!(address(typed).is_err(), "{typed}");
    }
}
