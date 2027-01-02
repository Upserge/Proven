//! The proven safety core.
//!
//! Every decision that lets Claude act is made here. Nothing in this crate reads files, uses the
//! network, looks at the clock or draws on screen, so each rule can be proven for every possible
//! sequence of events. The rules and their proofs are in `proofs/Proofs.lean`.
//!
//! Each decision hands out a permit. Permits have private fields and cannot be copied, so code
//! outside this crate cannot make one or use one twice.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;

pub mod approval;
pub mod chats;
pub mod facts;
pub mod history;
pub mod memory;
pub mod modes;
pub mod pairs;
pub mod project;
pub mod tools;
