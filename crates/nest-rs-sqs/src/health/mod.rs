//! Each instance's indicator (`health` feature): every queue its client
//! reached, asked for again, named for the crate and the instance, which
//! [`SqsModule`](crate::SqsModule) attaches for the instance it opens.

mod indicator;

pub(crate) use indicator::register;
