//! What a body holds of each type a column holds, as its schema says it.

use nest_rs_core::__private::schemars::schema_for;
use nest_rs_core::{Secret, input};
use nest_rs_database::__private::{Date, Decimal, Json, LocalDateTime, Time, Timestamp};
use nest_rs_orm_macros::column_type;
use serde_json::json;
use uuid::Uuid;

#[column_type(Uuid)]
struct RoomId(Uuid);

/// Its value has no schema, so its field says what a body holds.
#[column_type(Secret<String>)]
struct DoorCode(Secret<String>);

impl From<Secret<String>> for DoorCode {
    fn from(code: Secret<String>) -> Self {
        Self(code)
    }
}

#[input]
struct BookingDto {
    room_id: RoomId,
    booked_at: Timestamp,
    day: Date,
    opens: Time,
    starts: LocalDateTime,
    price: Decimal,
    seats: Json<Vec<i32>>,
    #[schemars(with = "String")]
    door_code: DoorCode,
}

/// Each in place: a `$ref` would name a type of the framework's in the app's document.
#[test]
fn a_body_holds_each_type_of_a_column_and_its_schema_says_what_is_read() {
    let said = schema_for!(BookingDto).to_value();
    let text = |format: &str| json!({"type": "string", "format": format});
    assert_eq!(
        said["properties"],
        json!({
            "room_id": text("uuid"),
            "booked_at": text("date-time"),
            "day": text("date"),
            "opens": text("partial-time"),
            "starts": text("partial-date-time"),
            "price": {"type": "string", "pattern": r"^-?\d+(\.\d+)?$"},
            "seats": {"type": "array", "items": {"type": "integer", "format": "int32"}},
            "door_code": {"type": "string"},
        })
    );
}
