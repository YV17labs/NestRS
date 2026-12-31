//! [`WireId`] and [`WireIp`] — an id and an address in a reply: one text on every edge.

use std::borrow::Cow;
use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator};
use uuid::Uuid;

macro_rules! said_as_its_text {
    ($(#[$doc:meta] $wire:ident($rust:ty)),+ $(,)?) => {$(
        #[$doc]
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $wire($rust);

        impl fmt::Display for $wire {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl FromStr for $wire {
            type Err = <$rust as FromStr>::Err;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                text.parse().map(Self)
            }
        }

        impl From<$rust> for $wire {
            fn from(held: $rust) -> Self {
                Self(held)
            }
        }

        impl From<$wire> for $rust {
            fn from(wire: $wire) -> Self {
                wire.0
            }
        }

        impl AsRef<$rust> for $wire {
            fn as_ref(&self) -> &$rust {
                &self.0
            }
        }

        // By hand: a derive would carry this rustdoc into every document.
        impl JsonSchema for $wire {
            fn inline_schema() -> bool {
                <$rust>::inline_schema()
            }

            fn schema_name() -> Cow<'static, str> {
                <$rust>::schema_name()
            }

            fn schema_id() -> Cow<'static, str> {
                <$rust>::schema_id()
            }

            fn json_schema(generator: &mut SchemaGenerator) -> Schema {
                <$rust>::json_schema(generator)
            }
        }
    )+};
}

said_as_its_text! {
    /// An id in a reply, which is as its `Uuid` is and converts into it.
    WireId(Uuid),
    /// An address in a reply, which is as its `IpAddr` is and converts into it.
    WireIp(IpAddr),
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, to_value};

    use super::*;

    #[test]
    fn each_is_its_text_and_reads_back_from_it() {
        // Any version, a key another system drew included.
        for text in [
            "01920000-0000-7000-8000-0000000001a1",
            "67e55044-10b1-426f-9247-bb680e5fe0c8",
        ] {
            let id = WireId::from(Uuid::parse_str(text).expect("a UUID"));
            assert_eq!(to_value(id).expect("its text"), text);
            assert_eq!(id.to_string(), text);
            assert_eq!(text.parse(), Ok(id));
            assert_eq!(from_value::<WireId>(text.into()).expect("an id"), id);
        }
        for text in ["192.0.2.7", "2001:db8::7"] {
            let ip = WireIp::from(text.parse::<IpAddr>().expect("an address"));
            assert_eq!(to_value(ip).expect("its text"), text);
            assert_eq!(ip.to_string(), text);
            assert_eq!(from_value::<WireIp>(text.into()).expect("an address"), ip);
        }
    }

    #[test]
    fn the_schema_of_each_is_what_it_holds_s() {
        assert_eq!(schemars::schema_for!(WireId), schemars::schema_for!(Uuid));
        assert_eq!(schemars::schema_for!(WireIp), schemars::schema_for!(IpAddr));
    }
}
