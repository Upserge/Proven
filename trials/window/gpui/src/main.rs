#![windows_subsystem = "windows"]
#[path = "../../chat.rs"]
mod chat;
use gpui::{prelude::*, *};
use gpui_component::{
    Root,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    text::TextView,
};
use std::time::Duration;

struct Main {
    chats: Vec<SharedString>,
    messages: Vec<(bool, SharedString)>,
    list: ListState,
    input: Entity<InputState>,
    answer: &'static str,
}

impl Main {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let messages: Vec<_> = chat::conversation().into_iter().map(|(m, s)| (m, s.into())).collect();
        let list = ListState::new(messages.len(), ListAlignment::Bottom, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        if chat::streaming() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                for i in 0..chat::STREAMED {
                    cx.background_executor().timer(Duration::from_millis(16)).await;
                    let _ = this.update(cx, |this, cx| {
                        let last = this.messages.last_mut().unwrap();
                        last.1 = format!("{}{}", last.1, chat::word(i)).into();
                        let n = this.messages.len();
                        this.list.remeasure_items(n - 1..n);
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        Self {
            chats: chat::chats().into_iter().map(Into::into).collect(),
            messages,
            list,
            input: cx.new(|cx| InputState::new(window, cx).placeholder("Reply to Claude")),
            answer: "waiting",
        }
    }
}

impl Render for Main {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chats = self.chats.clone();
        let this = cx.entity();
        div()
            .size_full()
            .flex()
            .bg(rgb(0xfaf9f5))
            .text_color(rgb(0x2b2a27))
            .font_family("Segoe UI")
            .text_size(px(15.))
            .child(
                div().w(px(240.)).h_full().flex().flex_col().p_2().bg(rgb(0xf0eee6)).child(Button::new("new").label("New chat")).child(
                    uniform_list("chats", chats.len(), move |r, _, _| {
                        r.map(|i| div().p(px(6.)).text_size(px(13.)).truncate().child(chats[i].clone())).collect::<Vec<_>>()
                    })
                    .flex_1(),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        list(self.list.clone(), move |i, _, cx| {
                            let (mine, text) = this.read(cx).messages[i].clone();
                            div()
                                .w_full()
                                .flex()
                                .justify_center()
                                .py(px(12.))
                                .child(
                                    div()
                                        .w(px(720.))
                                        .when(mine, |d| d.p_3().rounded_lg().bg(rgb(0xece7dd)))
                                        .child(TextView::markdown(("m", i), text).selectable(true)),
                                )
                                .into_any_element()
                        })
                        .flex_1(),
                    )
                    .child(
                        div().p_3().flex().justify_center().child(
                            div()
                                .w(px(720.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .p(px(10.))
                                .bg(white())
                                .border_1()
                                .border_color(rgb(0xd9d5c9))
                                .rounded(px(10.))
                                .child(div().flex_1().child(format!("Allow Claude to run cargo test? ({})", self.answer)))
                                .child(Button::new("deny").label("Deny").on_click(cx.listener(|t, _, _, cx| {
                                    t.answer = "denied";
                                    cx.notify()
                                })))
                                .child(Button::new("allow").primary().label("Allow").on_click(cx.listener(|t, _, _, cx| {
                                    t.answer = "allowed";
                                    cx.notify()
                                }))),
                        ),
                    )
                    .child(
                        div()
                            .p_3()
                            .flex()
                            .justify_center()
                            .child(div().w(px(720.)).child(Input::new(&self.input).aria_label("Message"))),
                    ),
            )
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1100.), px(760.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Proven trial".into()), ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            let main = cx.new(|cx| Main::new(window, cx));
            cx.new(|cx| Root::new(main, window, cx))
        })
        .detach();
        cx.activate(true);
    });
}
