//! Drives the Claude CLI. Every "allowed" sent to `claude` needs an `Approval` from the proven core.
mod change;
pub mod command;
pub mod git;
mod kind;
pub mod locate;
pub mod look;
mod process;
pub mod protocol;
pub mod session;
pub mod text;
pub mod trust;
