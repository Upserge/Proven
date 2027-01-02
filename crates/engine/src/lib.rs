//! Runs several `claude` sessions at once and keeps them going while windows come and go.
//!
//! Every start and every approval goes through the proven core. This crate reports events to it and
//! uses up the permits it hands out.
#![forbid(unsafe_code)]
mod days;
mod engine;
mod files;
mod keeper;
mod log;
mod notes;
mod record;
mod serve;
mod team;

pub use serve::serve;
