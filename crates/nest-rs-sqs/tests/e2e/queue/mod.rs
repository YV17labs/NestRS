//! The queue binding: the behaviour kit every queue backend runs, and what
//! the binding itself promises — a missing queue refused at boot, a dead
//! letter filed with its reason.

mod binding;
mod kit;
