//! The listener for foreign messages: a handled message deleted, a failed one
//! delivered again, a missing queue refused at boot — each case on a queue of
//! its own, created afresh.

mod worker;
