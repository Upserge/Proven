#![windows_subsystem = "windows"]
#[path = "../../chat.rs"]
mod chat;
use slint::*;
use std::rc::Rc;

slint! {
    import { ListView, LineEdit, Button, Palette } from "std-widgets.slint";
    export struct Block { code: bool, words: styled-text }
    export struct Message { mine: bool, blocks: [Block] }

    component Bubble inherits Rectangle {
        in property <Message> m;
        preferred-height: column.preferred-height + 24px;
        height: self.preferred-height;
        column := VerticalLayout {
            x: (parent.width - self.width) / 2;
            y: 12px;
            width: min(720px, parent.width - 48px);
            height: self.preferred-height;
            spacing: 8px;
            for b in m.blocks: Rectangle {
                background: b.code ? #f0ece4 : m.mine ? #ece7dd : transparent;
                border-radius: 8px;
                HorizontalLayout {
                    padding: b.code || m.mine ? 12px : 0px;
                    StyledText {
                        text: b.words;
                        selectable: true;
                        default-font-size: b.code ? 13px : 15px;
                        default-font-family: b.code ? "Consolas" : "Segoe UI";
                        default-color: #2b2a27;
                    }
                }
            }
        }
    }

    export component Main inherits Window {
        title: "Proven trial";
        preferred-width: 1100px;
        preferred-height: 760px;
        background: #faf9f5;
        in property <[string]> chats;
        in property <[Message]> messages;
        out property <string> answer: "waiting";
        callback bottom();
        public function to-bottom() { list.viewport-y = min(0px, list.visible-height - list.viewport-height); }
        HorizontalLayout {
            Rectangle {
                width: 240px;
                background: #f0eee6;
                VerticalLayout {
                    padding: 8px;
                    Button { text: "New chat"; }
                    ListView {
                        for c in chats: HorizontalLayout {
                            padding: 6px;
                            Text { text: c; font-size: 13px; color: #3d3d3a; overflow: elide; }
                        }
                    }
                }
            }
            VerticalLayout {
                list := ListView {
                    for m in messages: Bubble { m: m; }
                }
                HorizontalLayout {
                    padding: 12px;
                    alignment: center;
                    Rectangle {
                        width: 720px;
                        background: white;
                        border-width: 1px;
                        border-color: #d9d5c9;
                        border-radius: 10px;
                        HorizontalLayout {
                            padding: 10px;
                            spacing: 8px;
                            Text { text: "Allow Claude to run cargo test? (" + answer + ")"; vertical-alignment: center; horizontal-stretch: 1; color: #2b2a27; }
                            Button { text: "Deny"; clicked => { answer = "denied"; } }
                            Button { text: "Allow"; primary: true; clicked => { answer = "allowed"; } }
                        }
                    }
                }
                HorizontalLayout {
                    padding: 12px;
                    alignment: center;
                    LineEdit { width: 720px; placeholder-text: "Reply to Claude"; accessible-label: "Message"; }
                }
            }
        }
    }
}

/// StyledText knows inline Markdown and lists, so code blocks are split off here.
fn blocks(markdown: &str) -> ModelRc<Block> {
    let part = |(i, s): (usize, &str)| {
        let code = i % 2 == 1;
        let s = s.trim_matches('\n');
        let words = if code {
            StyledText::from_plain_text(s.split_once('\n').map_or(s, |x| x.1))
        } else {
            StyledText::from_markdown(s).unwrap_or_else(|_| StyledText::from_plain_text(s))
        };
        Block { code, words }
    };
    ModelRc::new(VecModel::from(markdown.split("```").enumerate().map(part).collect::<Vec<_>>()))
}

fn main() {
    let w = Main::new().unwrap();
    w.set_chats(ModelRc::new(VecModel::from(chat::chats().into_iter().map(SharedString::from).collect::<Vec<_>>())));
    let all = chat::conversation();
    let mut last = all.last().unwrap().1.clone();
    // Built when first shown, so a long chat does not hold every parsed message.
    let messages = Rc::new(VecModel::from(
        all.iter().map(|(mine, s)| Message { mine: *mine, blocks: blocks(s) }).collect::<Vec<_>>(),
    ));
    w.set_messages(messages.clone().into());
    let timer = Timer::default();
    let weak = w.as_weak();
    Timer::single_shot(std::time::Duration::from_millis(300), move || weak.unwrap().invoke_to_bottom());
    if chat::streaming() {
        let mut i = 0;
        let weak = w.as_weak();
        let started = std::time::Instant::now();
        timer.start(TimerMode::Repeated, std::time::Duration::from_millis(16), move || {
            if started.elapsed().as_secs() < 3 || i == chat::STREAMED {
                return;
            }
            last.push_str(chat::word(i));
            i += 1;
            messages.set_row_data(chat::MESSAGES - 1, Message { mine: false, blocks: blocks(&last) });
            weak.unwrap().invoke_to_bottom();
        });
    }
    w.run().unwrap();
}
