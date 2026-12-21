//! Test doubles: the one frame every opaque failure answers, and a value saying
//! whom it was written for.

use nest_rs_core::__private::{Audience, audience};
use nest_rs_core::{OPAQUE_CLIENT_MESSAGE, code};
use serde::{Serialize, Serializer};

use crate::envelope::WsError;

/// That `frame` is the opaque one: the constant sentence and the `INTERNAL`
/// code beside it, as the class's problem frame reads, and nothing else.
pub(crate) fn assert_opaque(frame: &WsError) {
    assert_eq!(
        serde_json::to_value(frame).expect("a frame serializes"),
        serde_json::json!({
            "error": OPAQUE_CLIENT_MESSAGE,
            "code": code::INTERNAL.as_str(),
        }),
    );
}

/// Says whom it was written for.
pub(crate) struct WrittenFor;

impl Serialize for WrittenFor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(match audience() {
            Audience::Caller => "the caller",
            _ => "others",
        })
    }
}
