//! The tools that Claude uses to save and read notes, as plain data for whoever carries the calls.
use crate::{Chat, Error, MayRead, Memory, Result, Saved, Update};
use serde_json::Value;

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema
    pub input: &'static str,
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "remember",
        description: "Save one fact that other chats in this project will need, such as a decision, a \
            convention or something surprising about the code. Every running chat in the project receives \
            it. Write one self-contained sentence or two. Never save passwords, keys or other secrets. If \
            a note you were given is wrong or out of date, save the correct fact and put the old note's \
            number in `replaces`.",
        input: r#"{"type":"object","properties":{"fact":{"type":"string","maxLength":1000},"replaces":{"type":"integer","minimum":1,"description":"Number of the note that this one corrects"}},"required":["fact"],"additionalProperties":false}"#,
    },
    Tool {
        name: "recall",
        description: "Read the saved notes of this project, or of another project if the person has allowed \
            it. New notes of this project reach you without asking.",
        input: r#"{"type":"object","properties":{"project":{"type":"integer","minimum":0,"description":"Number of another project. Leave out for this one."},"after":{"type":"integer","minimum":0,"description":"Only notes with a higher number than this"}},"additionalProperties":false}"#,
    },
];

/// Is this one of our tools, called only with fields that it has? A misspelt field must not be
/// ignored: a correction would become a second note.
fn fits(tool: &str, input: &Value) -> bool {
    let Some(tool) = TOOLS.iter().find(|t| t.name == tool) else { return false };
    let schema: Value = serde_json::from_str(tool.input).unwrap_or_default();
    input.as_object().is_some_and(|given| given.keys().all(|name| schema["properties"].get(name).is_some()))
}

/// Leaves out `null` as if it were absent, and refuses anything that is not a whole number.
fn number(input: &Value, name: &str) -> Result<Option<u64>> {
    match input.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or(Error::BadCall),
    }
}

impl Memory {
    /// Answers one call. Mistakes that Claude can put right come back as an answer with `failed` set;
    /// an error means that the memory itself could not be used. Pass the answer to `delivered` once
    /// Claude has it.
    pub fn answer(&mut self, chat: Chat, tool: &str, input: &Value, may_read: MayRead) -> Result<Update> {
        match self.try_answer(chat, tool, input, may_read) {
            Err(e @ (Error::Storage(_) | Error::Damaged | Error::Newer)) => Err(e),
            Err(e) => Ok(Update::say(chat, e.to_string(), true)),
            Ok(update) => Ok(update),
        }
    }

    fn try_answer(&mut self, chat: Chat, tool: &str, input: &Value, may_read: MayRead) -> Result<Update> {
        if !fits(tool, input) {
            return Err(Error::BadCall);
        }
        match tool {
            "remember" => {
                let text = input.get("fact").and_then(Value::as_str).ok_or(Error::BadCall)?;
                let said = match self.save(chat, text, number(input, "replaces")?)? {
                    Saved::InUse(n) => {
                        format!("Saved as note {n}. Other chats in this project will receive it.")
                    }
                    Saved::Already(n) => format!("Note {n} already says this."),
                    Saved::Waits(n) => format!(
                        "Saved as note {n}. This chat may have read from the web or a connected tool, so other \
                         chats receive the note only after the person approves it."
                    ),
                };
                Ok(Update::say(chat, said, false))
            }
            "recall" => {
                let project = number(input, "project")?.unwrap_or(chat.project);
                self.recall(chat, project, number(input, "after")?.unwrap_or(0), may_read)
            }
            _ => Err(Error::BadCall),
        }
    }
}
