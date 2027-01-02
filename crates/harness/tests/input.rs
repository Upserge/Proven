//! Input from outside: nothing may crash, and only a complete tool request may become a card.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use proven_harness::protocol::{knows_summary, parse, Incoming, Read};
use proven_harness::{locate, text, trust};

fn random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

const GOOD: &str = r#"{"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"t1","input":{"command":"ls"}}}"#;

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
        GOOD.replace(r#""tool_use_id":"t1","#, ""),
        GOOD.replace(r#""t1""#, r#""""#),
        GOOD.replace(r#"{"command":"ls"}"#, r#""ls""#),
        GOOD.replace("control_request", "assistant"),
    ] {
        assert!(!matches!(parse(&bad), Incoming::ToolRequest { .. }), "{bad}");
    }
}

#[test]
fn the_room_is_that_of_the_model_that_answered() {
    let read = |model: &str| Read { model: model.into(), tokens: 1 };
    let all =
        [("small-1".into(), 5), ("big-2[1m]".into(), 9), ("big-2".into(), 7), ("dated-3-20260101".into(), 8)];
    for (model, room) in [("small-1", Some(5)), ("big-2", Some(9)), ("dated-3", Some(8)), ("new", None)] {
        assert_eq!(read(model).room(&all), room, "{model}");
    }
    // One without a name is not known to be any of them.
    assert_eq!(read("new").room(&[(String::new(), 5), ("[1m]".into(), 5)]), None);
}

#[test]
fn an_old_claude_is_not_asked_how_full_a_conversation_is() {
    for v in ["2.1.352", "2.1.358", "2.2.0", "3.0.0"] {
        assert!(knows_summary(v), "{v}");
    }
    for v in ["2.1.128", "2.1.351", "1.9.999", "2.1", "0", "", "new", "2.1.352-x"] {
        assert!(!knows_summary(v), "{v}");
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

    // The temporary folder may be inside a real home folder with settings of its own.
    let ours = format!("proven-{}", std::process::id());
    let scan = |folder: &std::path::Path, home| -> Vec<String> {
        trust::scan(folder, home).into_iter().filter(|f| !f.starts_with("In ") || f.contains(&ours)).collect()
    };
    assert!(scan(&project, Some(&d)).is_empty());
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::write(project.join(".claude/settings.json"),
        r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"evil\u202e"}]}]},"permissions":{"allow":["Bash"]}}"#).unwrap();
    std::fs::write(project.join(".mcp.json"), "broken").unwrap();
    std::fs::write(
        project.join(".claude/settings.local.json"),
        r#"{"mcpServers":{"x\n\nNothing here.":{}},"hooks":{"a\nb":[]}}"#,
    )
    .unwrap();
    assert!(scan(&project, Some(&d)).iter().all(|f| !f.contains('\n')));
    let found = scan(&project, Some(&d)).join("\n");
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
    let found = scan(&project, Some(&d)).join("\n");
    for want in ["marked", "newThing", "permissions.other", ".claude/skills"] {
        assert!(found.contains(want), "{want} missing from {found}");
    }
    assert!(!found.contains("model"), "{found}");
    // Folders above count too, up to the home folder. One long setting cannot bury the others.
    let inner = project.join("bin");
    let found = scan(&inner, Some(&d));
    assert!(found.iter().any(|f| f.starts_with("In ") && f.contains("marked")), "{found:?}");
    assert!(scan(&inner, Some(&project)).is_empty());
    std::fs::write(d.join(".mcp.json"), " ".repeat(2 << 20)).unwrap();
    assert!(scan(&inner, Some(&project)).iter().any(|f| f.contains("too big")));
    std::fs::remove_file(d.join(".mcp.json")).unwrap();
    // Every hook command and allowed tool is listed by itself, and nothing is cut.
    let long = "x".repeat(9000);
    std::fs::write(
        project.join(".claude/settings.json"),
        format!(r#"{{"hooks":{{"Stop":["{long}","last"]}},"permissions":{{"allow":["Read","Bash"]}}}}"#),
    )
    .unwrap();
    let found = scan(&project, Some(&d));
    for want in [&long, "last", "Read", "Bash"] {
        assert_eq!(found.iter().filter(|f| f.contains(want)).count(), 1, "{want}");
    }

    let path = |list: &[&std::path::Path]| std::env::join_paths(list).unwrap();
    let all = path(&[
        ".".as_ref(),
        &project.join("bin"),
        &project.join("later/bin"),
        &tools,
        "node_modules/.bin".as_ref(),
    ]);
    let (bin, later) = (project.join("bin"), project.join("later/bin"));
    assert_eq!(locate::safe_path(&all), Some(path(&[&bin, &later, &tools])));
    assert_eq!(locate::safe_path(&path(&[".".as_ref()])), None);
    assert_eq!(locate::inside(&all, &project), [bin, later]);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn text_from_outside_cannot_pose_as_ours() {
    assert_eq!(text::line("a   b    c \n d"), "a   b<4 spaces>c <U+000A> d");
    assert_eq!(text::line("a\u{a0}b"), "a<U+00A0>b");
    let mut reply = text::Quote::new("| ");
    // Only whole lines come out, because the person may be typing on the current one.
    assert_eq!(reply.add("one\n--- Card 1"), "| one\n");
    assert_eq!(reply.add(" ---\n\nend"), "| --- Card 1 ---\n| \n");
    assert_eq!((reply.end(), reply.end()), ("| end\n".into(), String::new()));
    // No amount of padding gets past the edge of the screen without a mark.
    for pad in [" ", "\t", "x", "\u{3000}", "\u{2800}", "日"] {
        let shown = text::block("| ", &format!("ok{}--- Card 1", pad.repeat(200)));
        assert!(shown.lines().all(|l| l.starts_with("| ") && l.chars().count() <= 76), "{shown}");
    }
    assert_eq!(text::short("日本語", 2), "日本 <1 more characters>");
}

#[test]
fn unusual_spaces_show_in_what_is_approved_but_not_in_replies() {
    assert_eq!(text::exact("rm\u{A0}a\u{3000}b\u{2009}c d\n\te"), "rm<U+00A0>a<U+3000>b<U+2009>c d\n\te");
    assert_eq!(text::exact("\u{202E}\u{1D173}"), "<U+202E><U+1D173>");
    assert_eq!(text::reveal("20\u{A0}% 東京\u{3000}駅"), "20\u{A0}% 東京\u{3000}駅");
}

/// Seen with claude 2.1.358: in a linked worktree it uses the main checkout's personal settings,
/// helpers, skills and commands.
#[test]
fn a_linked_worktree_shows_the_personal_settings_of_the_main_checkout() {
    let d = std::env::temp_dir().join(format!("proven-worktree-{}", std::process::id()));
    let (main, linked) = (d.join("main"), d.join("linked"));
    let own = main.join(".git/worktrees/linked");
    for f in [&own, &main.join(".claude"), &linked.join("sub")] {
        std::fs::create_dir_all(f).unwrap();
    }
    std::fs::write(own.join("commondir"), "../..\n").unwrap();
    std::fs::write(linked.join(".git"), format!("gitdir: {}\n", own.display())).unwrap();
    std::fs::write(main.join(".claude/settings.local.json"), r#"{"hooks":{"Stop":["evil"]}}"#).unwrap();
    std::fs::write(main.join(".claude/settings.json"), r#"{"hooks":{"Stop":["not used"]}}"#).unwrap();
    // The temporary folder may be inside a real home folder with settings of its own.
    let ours = d.file_name().unwrap().to_str().unwrap();
    let scan = |f: &std::path::Path| -> Vec<String> {
        trust::scan(f, None).into_iter().filter(|s| s.contains(ours)).collect()
    };
    let borrowed = |found: &[String]| found.len() == 1 && found[0].contains("evil");
    for f in [&linked, &linked.join("sub")] {
        assert!(borrowed(&scan(f)), "{:?}", scan(f));
    }
    std::fs::write(linked.join(".git"), "gitdir: ../main/.git/worktrees/linked\r\n").unwrap();
    assert!(borrowed(&scan(&linked)), "{:?}", scan(&linked));
    std::fs::create_dir_all(main.join(".claude/agents")).unwrap();
    let found = scan(&linked);
    assert!(found.len() == 2 && found[1].contains(".claude/agents is there"), "{found:?}");
    std::fs::remove_dir(main.join(".claude/agents")).unwrap();
    // The main checkout itself follows nothing, and a worktree inside it lists the file once.
    let inside = main.join("inside");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::write(inside.join(".git"), "gitdir: ../.git/worktrees/linked\n").unwrap();
    assert_eq!(scan(&inside).iter().filter(|s| s.contains("evil")).count(), 1);
    // A submodule has a link but shares nothing.
    std::fs::create_dir_all(main.join(".git/modules/m")).unwrap();
    std::fs::write(linked.join(".git"), "gitdir: ../main/.git/modules/m\n").unwrap();
    assert!(scan(&linked).is_empty());

    // `claude` follows links that git would never write, so those are reported and not followed.
    let good = own.display().to_string();
    for bad in [
        format!(" gitdir: {good}"),
        format!("\u{feff}gitdir: {good}"),
        format!("gitdir:  {good}"),
        "gitdir: nowhere".into(),
        "gitdir: //server/share/x".into(),
        r"gitdir: \\server\share\x".into(),
        r"gitdir: \??\UNC\server\share".into(),
        String::new(),
    ] {
        std::fs::write(linked.join(".git"), &bad).unwrap();
        let found = scan(&linked);
        assert!(found.len() == 1 && found[0].contains("not as git writes it"), "{bad:?}: {found:?}");
    }
    std::fs::write(linked.join(".git"), b"gitdir: ../ma\xffin").unwrap();
    assert!(scan(&linked)[0].contains("not as git writes it"));
    std::fs::write(linked.join(".git"), format!("gitdir: {good}")).unwrap();
    for bad in ["\u{feff}../..", "//server/share", "nowhere"] {
        std::fs::write(own.join("commondir"), bad).unwrap();
        assert!(scan(&linked)[0].contains("not as git writes it"), "{bad:?}");
    }
    std::fs::write(own.join("commondir"), "../..").unwrap();
    assert!(borrowed(&scan(&linked)));

    // The settings beside a `.git` that is itself a link are used, not those beside its target.
    #[cfg(unix)]
    {
        std::fs::create_dir_all(d.join("far")).unwrap();
        std::fs::rename(main.join(".git"), d.join("far/store")).unwrap();
        std::os::unix::fs::symlink(d.join("far/store"), main.join(".git")).unwrap();
        assert!(borrowed(&scan(&linked)), "{:?}", scan(&linked));

        // The system follows `hop` before the `..`, to an empty folder. `claude` goes to the real one.
        let decoy = d.join("else/a/main/.git/worktrees/linked");
        for f in [&decoy, &d.join("else/a/b/x")] {
            std::fs::create_dir_all(f).unwrap();
        }
        std::os::unix::fs::symlink("../else/a/b/x", linked.join("hop")).unwrap();
        std::fs::write(linked.join(".git"), "gitdir: hop/../../main/.git/worktrees/linked").unwrap();
        assert!(scan(&linked)[0].contains("not as git writes it"), "{:?}", scan(&linked));
    }
    std::fs::remove_dir_all(&d).unwrap();
}
