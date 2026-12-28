//! A window that starts the background process, starts a thread, asks for something and then hangs,
//! so that a test can kill it. Arguments: background process, claude, folder.
use proven_link::{open, Event, Message, Mode, Reply, Request};
use std::path::Path;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (s, mut r) = open(&proven_link::home().unwrap(), Path::new(&args[0])).unwrap();
    s.send(Request::Look { folder: args[2].clone(), program: Some(args[1].clone()) }).unwrap();
    loop {
        match r.receive().unwrap().unwrap() {
            Message::Answer { result: Ok(Reply::Look(l)), .. } => {
                s.send(Request::Trust { folder: l.folder.clone(), seen: l.seen }).unwrap();
                s.send(Request::Start {
                    folder: l.folder,
                    chat: None,
                    model: None,
                    effort: None,
                    mode: Mode::Ask,
                    main: false,
                })
                .unwrap();
            }
            Message::Answer { result: Ok(Reply::Started { thread, .. }), .. } => {
                s.send(Request::Say { thread, text: "ask from the first window".into() }).unwrap();
            }
            Message::Event { event: Event::Card(_), .. } => {
                println!("{}", r.process);
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
            _ => {}
        }
    }
}
