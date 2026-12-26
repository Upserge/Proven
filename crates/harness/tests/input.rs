//! Input from outside: nothing may crash, and only a complete tool request may become a card.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use proven_harness::protocol::{parse, Incoming};
use proven_harness::{locate, text, trust};

fn random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

const GOOD: &str = r#"{"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}"#;

#[test]
fn damaged_lines_never_crash() {
    let mut seed = 42;
    for _ in 0..200_000 {
        let mut b = GOOD.as_bytes().to_vec();
        for _ in 0..1 + random(&mut seed) % 4 {
            let i = random(&mut seed) as usize % b.len().max(1);
            if b.is_empty() {
                break;
            }
            match random(&mut seed) % 3 {
                0 => b[i] = random(&mut seed) as u8,
                1 => drop(b.remove(i)),
                _ => b.truncate(i.max(1)),
            }
        }
        let line = String::from_utf8_lossy(&b);
        if let Incoming::ToolRequest { .. } = parse(&line) {
            let v: serde_json::Value = serde_json::from_str(&line).unwrap();
            assert!(v["request"]["tool_name"].is_string() && v["request"]["input"].is_object());
        }
    }
}

#[test]
fn only_a_complete_request_is_a_card() {
    assert!(matches!(parse(GOOD), Incoming::ToolRequest { .. }));
    for bad in [
        GOOD.replace("can_use_tool", "other"),
        GOOD.replace(r#""tool_name":"Bash","#, ""),
        GOOD.replace(r#"{"command":"ls"}"#, r#""ls""#),
        GOOD.replace("control_request", "assistant"),
    ] {
        assert!(!matches!(parse(&bad), Incoming::ToolRequest { .. }), "{bad}");
    }
}

#[test]
fn hidden_characters_become_visible() {
    assert_eq!(text::reveal("rm\u{202E}x\u{200B}\u{1b}[2J\r"), "rm<U+202E>x<U+200B><U+001B>[2J<U+000D>");
    for c in '\0'..=char::MAX {
        assert!(!text::reveal(&c.to_string()).chars().any(text::is_hidden));
    }
    let odd = std::path::Path::new("a\nb\u{1b}[8m\tc");
    assert_eq!(text::path(odd), "a<U+000A>b<U+001B>[8m<U+0009>c");
    assert_eq!(text::reveal("naïve 日本語\n\tok"), "naïve 日本語\n\tok");
}

#[test]
fn a_project_cannot_supply_claude() {
    let d = std::env::temp_dir().join(format!("proven-{}", std::process::id()));
    let (project, tools) = (d.join("project"), d.join("tools"));
    std::fs::create_dir_all(project.join("bin")).unwrap();
    std::fs::create_dir_all(&tools).unwrap();
    let name = if cfg!(windows) { "claude.exe" } else { "claude" };
    std::fs::write(project.join("bin").join(name), "").unwrap();
    std::fs::write(tools.join(name), "").unwrap();
    assert!(matches!(
        locate::check(&project.join("bin").join(name), &project),
        Err(locate::Problem::InsideProject(_))
    ));
    assert!(locate::check(&tools.join(name), &project).is_ok());
    assert_eq!(locate::check(&tools.join("missing"), &project), Err(locate::Problem::NotFound));
    let path = std::env::join_paths(["relative".into(), tools.clone()]).unwrap();
    assert_eq!(locate::on_path(&path), Some(tools.join(name)));

    let plain = locate::folder(&project).unwrap();
    assert!(plain.is_absolute() && !plain.to_string_lossy().starts_with(r"\\?\"), "{plain:?}");
    assert!(locate::folder(&tools.join(name)).is_err() && locate::folder(&d.join("missing")).is_err());

    // A link is followed once, so changing it later cannot swap the folder that was checked.
    let link = d.join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&project, &link).unwrap();
    #[cfg(windows)]
    assert!(std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([&link, &project])
        .status()
        .unwrap()
        .success());
    assert_eq!(locate::folder(&link).unwrap(), plain);

    assert!(trust::scan(&project).is_empty());
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::write(project.join(".claude/settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"evil\u202e"}]}]},"permissions":{"allow":["Bash"]}}"#).unwrap();
    std::fs::write(project.join(".mcp.json"), "broken").unwrap();
    std::fs::write(
        project.join(".claude/settings.local.json"),
        r#"{"mcpServers":{"x\n\nNothing here.":{}},"hooks":{"a\nb":[]}}"#,
    )
    .unwrap();
    assert!(trust::scan(&project).iter().all(|f| !f.contains('\n')));
    let found = trust::scan(&project).join("\n");
    for want in ["SessionStart", "evil<U+202E>", "without asking", "could not be understood"] {
        assert!(found.contains(want), "{want} missing from {found}");
    }

    // A byte order mark hides nothing, and settings and folders we do not know are listed.
    std::fs::write(
        project.join(".claude/settings.json"),
        "\u{feff}{\"model\":\"x\",\"hooks\":{\"Stop\":[\"marked\"]},\"newThing\":1,\"permissions\":{\"other\":2}}",
    )
    .unwrap();
    std::fs::create_dir_all(project.join(".claude/skills")).unwrap();
    let found = trust::scan(&project).join("\n");
    for want in ["marked", "newThing", "permissions.other", ".claude/skills"] {
        assert!(found.contains(want), "{want} missing from {found}");
    }
    assert!(!found.contains("model"), "{found}");
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn text_from_outside_cannot_pose_as_ours() {
    assert_eq!(text::line("a   b    c \n d"), "a   b<4 spaces>c <U+000A> d");
    let mut fresh = true;
    let shown: String =
        ["one\n", "--- Card 1", " ---\n\nend"].iter().map(|t| text::quote(t, &mut fresh)).collect();
    assert_eq!(shown, "| one\n| --- Card 1 ---\n| \n| end");
    assert!(!fresh);
}
