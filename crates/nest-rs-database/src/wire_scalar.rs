//! What a value said as its text is on GraphQL: the scalar async-graphql has of that name.

use async_graphql::{Description, InputValueError, InputValueResult, Scalar, ScalarType, Value};

use crate::date::Date;
use crate::decimal::Decimal;
use crate::local_date_time::LocalDateTime;
use crate::time::Time;
use crate::timestamp::Timestamp;
use crate::wire_id::{WireId, WireIp};

/// `$type`, on GraphQL the scalar `$name`: its text, told that `$expected` was where it is none. A
/// schema prints the first scalar registered of a name, so it says async-graphql's own `$words`,
/// and none where that says none.
macro_rules! wire_scalar {
    ($type:ident $name:tt, $expected:literal $(, by $url:tt)?, says $words:literal) => {
        // No `///`, which rustdoc would read as Markdown and refuse.
        impl Description for $type {
            fn description() -> &'static str {
                $words
            }
        }

        wire_scalar!($type $expected (name = $name $(, specified_by_url = $url)?, use_type_description));
    };
    ($type:ident $name:tt, $expected:literal) => {
        wire_scalar!($type $expected (name = $name));
    };
    ($type:ident $expected:literal $said:tt) => {
        #[Scalar $said]
        impl ScalarType for $type {
            fn parse(value: Value) -> InputValueResult<Self> {
                let read = match &value {
                    Value::String(written) => written.parse().ok(),
                    _ => None,
                };
                read.ok_or_else(|| InputValueError::custom(concat!("expected ", $expected)))
            }

            fn to_value(&self) -> Value {
                Value::String(self.to_string())
            }
        }
    };
}

wire_scalar!(WireId "ID", "a UUID");
wire_scalar!(Time "Time", "a time, such as 21:15:00");
wire_scalar!(Decimal "Decimal", "a decimal in a text, such as 12.50");
wire_scalar!(WireIp "IP", "an IPv4 or an IPv6 address", says
    "A field whose value is either an IPv4 or IPv6 address: https://en.wikipedia.org/wiki/IP_address.");
wire_scalar!(Timestamp "DateTime", "an RFC 3339 date-time",
    by "https://datatracker.ietf.org/doc/html/rfc3339", says
    "Implement the DateTime<FixedOffset> scalar\n\nThe input/output is a string in RFC3339 format.");
wire_scalar!(Date "Date", "a date, such as 2026-12-24", says
    "ISO 8601 calendar date without timezone.\nFormat: %Y-%m-%d\n\n# Examples\n\n* `1994-11-13`\n* \
     `2000-02-24`");
wire_scalar!(LocalDateTime "LocalDateTime",
    "a date and a time with no zone, such as 2026-12-24T21:15:00", says
    "A local datetime without timezone offset.\n\nThe input/output is a string in ISO 8601 format \
     without timezone, including\nsubseconds. E.g. \"2022-01-12T07:30:19.12345\".");

#[cfg(test)]
mod tests {
    use async_graphql::registry::{MetaType, Registry};
    use async_graphql::{ID, InputType};
    use chrono::{DateTime, FixedOffset};
    use sqlx::types::time;

    use super::*;

    /// How a schema prints the scalar `T` registers: its name, what it says and where it is
    /// specified.
    fn printed<T: InputType>() -> [Option<String>; 3] {
        let mut registry = Registry::default();
        T::create_type_info(&mut registry);
        let Some(MetaType::Scalar {
            name,
            description,
            specified_by_url,
            ..
        }) = registry.types.remove(&*T::type_name())
        else {
            panic!("no scalar is registered");
        };
        [Some(name), description, specified_by_url]
    }

    /// Two of one name in a schema would be printed as the first registered says, so a schema
    /// would read otherwise as its types are met in another order.
    #[test]
    fn a_scalar_is_printed_as_async_graphql_s_own_of_that_name() {
        let theirs = printed::<DateTime<FixedOffset>>();
        assert_eq!(printed::<Timestamp>(), theirs);
        assert_eq!(printed::<Date>(), printed::<time::Date>());
        assert_eq!(
            printed::<LocalDateTime>(),
            printed::<time::PrimitiveDateTime>()
        );
        assert_eq!(printed::<Decimal>(), printed::<rust_decimal::Decimal>());
        assert_eq!(printed::<WireId>(), printed::<ID>());
    }

    #[test]
    fn a_scalar_is_read_from_its_text_alone() {
        let read = |value: Value| <Timestamp as ScalarType>::parse(value);
        let text = "2026-12-24T21:15:00Z";
        let instant = read(text.into()).expect("an instant");
        assert_eq!(ScalarType::to_value(&instant), Value::from(text));
        let Err(refused) = read(Value::from("yesterday, by member1@example.test")) else {
            panic!("no instant");
        };
        let said = format!("{refused:?}");
        assert!(said.contains("expected an RFC 3339 date-time"), "{said}");
        assert!(!said.contains("member1"), "it quotes what it read: {said}");
        assert!(read(1.into()).is_err());
    }
}
