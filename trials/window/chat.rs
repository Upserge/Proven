//! The same made-up conversation for both windows.
pub const MESSAGES: usize = 2000;

/// (from the person, Markdown)
pub fn conversation() -> Vec<(bool, String)> {
    (0..MESSAGES)
        .map(|i| {
            if i % 2 == 0 {
                (true, format!("Question {}: why does the export button do nothing in Safari, and can you fix it?", i / 2))
            } else {
                let mut s = format!(
                    "I looked at **answer {}**. The button calls `saveBlob`, which Safari blocks unless it runs directly inside the click. Here is what I found, in order of how likely each one is to matter for the people who reported it:\n\n- The file is built *after* a network call, so Safari no longer counts it as a click.\n- The link is removed before the download starts.\n- 日本語 and emoji names are fine. ✅\n",
                    i / 2
                );
                if i % 4 == 1 {
                    s.push_str("\n```rust\nfn save(name: &str, data: &[u8]) -> io::Result<()> {\n    let mut file = File::create(name)?; // made before the wait\n    file.write_all(data)\n}\n```\n");
                }
                s.push_str("\nI can change it so the file is prepared first. Shall I?");
                (false, s)
            }
        })
        .collect()
}

pub fn chats() -> Vec<String> {
    (1..=40).map(|i| format!("Fix Safari export button {i}")).collect()
}

/// `--stream` makes the last answer grow by a word every 16 ms, for ten seconds.
pub fn streaming() -> bool {
    std::env::args().any(|a| a == "--stream")
}
pub const STREAMED: usize = 600;
pub fn word(i: usize) -> &'static str {
    ["The ", "button ", "**works** ", "again ", "in ", "`Safari` ", "now, ", "and ", "nothing ", "else ", "changed. "][i % 11]
}
