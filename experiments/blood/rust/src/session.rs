//! One conversation: what `claude` says goes in, and what to tell it and the person comes out. It
//! starts nothing and reads nothing, so the tests can play `claude`.
use crate::protocol::{self, Incoming};
use proven_core::approval::{self, Action, Event, Gate};
use std::borrow::Cow;
use std::collections::HashMap;

struct Card {
    card: u64,
    id: u64,
    request: String,
    input: String,
}

pub struct Session {
    gate: Option<Gate>,
    /// A number for each request id that `claude` used.
    ids: HashMap<String, u64>,
    cards: Vec<Card>,
    next_card: u64,
}

impl Default for Session {
    fn default() -> Self {
        Self { gate: Some(approval::new()), ids: HashMap::new(), cards: Vec::new(), next_card: 0 }
    }
}

/// What the person has to see.
#[derive(Debug, PartialEq)]
pub enum Update<'a> {
    Text(Cow<'a, str>),
    Card { card: u64, tool: Cow<'a, str>, input: &'a str },
    CardGone(u64),
    TurnEnded(bool),
    None,
}

impl Session {
    fn step(&mut self, e: Event) -> Action {
        let (gate, action) = approval::step(self.gate.take().unwrap_or_else(approval::new), e);
        self.gate = Some(gate);
        action
    }

    fn number(&mut self, request: &str) -> u64 {
        let next = self.ids.len() as u64 + 1;
        *self.ids.entry(request.to_owned()).or_insert(next)
    }

    /// Takes a request's card off the screen.
    fn drop_card(&mut self, id: u64) -> Option<u64> {
        let at = self.cards.iter().position(|c| c.id == id)?;
        Some(self.cards.remove(at).card)
    }

    /// Handles one line. What has to be sent back is added to `out`.
    pub fn hear<'a>(&mut self, line: &'a [u8], out: &mut String) -> Update<'a> {
        match protocol::parse(line) {
            Incoming::ToolRequest { request, tool, input } => {
                let id = self.number(&request);
                self.drop_card(id);
                self.next_card += 1;
                let card = self.next_card;
                self.step(Event::Request { id, card });
                self.cards.push(Card { card, id, request: request.into_owned(), input: input.to_owned() });
                Update::Card { card, tool, input }
            }
            Incoming::RequestCancelled { request } => {
                let id = self.number(&request);
                self.step(Event::Cancel { id });
                self.drop_card(id).map_or(Update::None, Update::CardGone)
            }
            Incoming::OtherRequest { request, kind } => {
                out.push_str(&protocol::unsupported(&request, &kind));
                Update::None
            }
            Incoming::Text(text) => Update::Text(text),
            Incoming::TurnEnded(ok) => Update::TurnEnded(ok),
            Incoming::Other | Incoming::Garbage => {
                self.step(Event::Unknown);
                Update::None
            }
        }
    }

    /// The person answered a card. Returns false if that card is not on screen any more.
    pub fn answer(&mut self, card: u64, yes: bool, out: &mut String) -> bool {
        let Some(at) = self.cards.iter().position(|c| c.card == card) else { return false };
        let c = self.cards.remove(at);
        let e = if yes { Event::UserAllow { id: c.id, card } } else { Event::UserDeny { id: c.id } };
        out.push_str(&match self.step(e) {
            Action::Allow(permit) => protocol::allow(permit, &c.request, &c.input),
            _ => protocol::deny(&c.request, "The person said no."),
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(id: &str, command: &str) -> String {
        format!(
            r#"{{"type":"control_request","request_id":"{id}","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"{command}","b":1,"a":2}}}}}}"#
        )
    }

    #[test]
    fn an_allowed_request_goes_back_exactly_as_it_came() {
        let (mut s, mut out) = (Session::default(), String::new());
        let input = r#"{"command":"ls","b":1,"a":2}"#;
        assert_eq!(
            s.hear(ask("r1", "ls").as_bytes(), &mut out),
            Update::Card { card: 1, tool: "Bash".into(), input }
        );
        assert!(out.is_empty() && s.answer(1, true, &mut out));
        assert!(out.contains(&format!(r#""behavior":"allow","updatedInput":{input}"#)));
        assert!(!s.answer(1, true, &mut out));
    }

    #[test]
    fn an_old_click_cannot_approve_new_text() {
        let (mut s, mut out) = (Session::default(), String::new());
        s.hear(ask("r1", "safe").as_bytes(), &mut out);
        s.hear(ask("r1", "dangerous").as_bytes(), &mut out);
        assert!(!s.answer(1, true, &mut out) && out.is_empty());
        assert!(s.answer(2, true, &mut out) && out.contains("dangerous"));
    }

    #[test]
    fn what_is_new_or_incomplete_is_refused_and_never_shown() {
        let (mut s, mut out) = (Session::default(), String::new());
        for line in [
            r#"{"type":"control_request","request_id":"r8","request":{"subtype":"brand_new"}}"#,
            r#"{"type":"control_request","request_id":"r9","request":{"subtype":"can_use_tool","tool_name":"Bash"}}"#,
        ] {
            out.clear();
            assert_eq!(s.hear(line.as_bytes(), &mut out), Update::None);
            assert!(out.contains(r#""subtype":"error""#));
        }
        out.clear();
        let trailing = ask("r1", "x") + " trailing";
        for line in ["", "not json", "[1,2]", r#"{"type":5}"#, &trailing, r#"{"type":"control_request"}"#] {
            assert_eq!(s.hear(line.as_bytes(), &mut out), Update::None);
        }
        assert!(out.is_empty());
    }
}
