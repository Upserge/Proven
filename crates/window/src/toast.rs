//! What a notification says, in the form that Windows takes.

/// Text that means nothing but itself inside XML.
fn plain(s: &str) -> String {
    let one = |c: char| match c {
        '&' => "&amp;".into(),
        '<' => "&lt;".into(),
        '>' => "&gt;".into(),
        '"' => "&quot;".into(),
        '\'' => "&apos;".into(),
        c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => " ".into(),
        c => c.to_string(),
    };
    s.chars().map(one).collect()
}

/// Without a sound.
pub fn xml(title: &str, text: &str) -> String {
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual><audio silent="true"/></toast>"#,
        plain(title),
        plain(text)
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_title_cannot_change_the_notification() {
        let x = super::xml("</text><actions>\u{1}&\"'", "b");
        assert!(
            x.contains("<text>&lt;/text&gt;&lt;actions&gt; &amp;&quot;&apos;</text><text>b</text>"),
            "{x}"
        );
    }
}
