//! [`Finite`] — a value read for a number no document holds.

use std::fmt::{Error, Result};

use serde::ser::{
    Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant, SerializeTuple,
    SerializeTupleStruct, SerializeTupleVariant, Serializer,
};

/// The serializer that refuses a NaN or an infinity, at any depth, and writes nothing.
pub(crate) struct Finite;

macro_rules! held {
    ($($method:ident: $held:ty),+ $(,)?) => {$(
        fn $method(self, _: $held) -> Result {
            Ok(())
        }
    )+};
}

macro_rules! opened {
    ($($method:ident($($said:ty),+)),+ $(,)?) => {$(
        fn $method(self, $(_: $said),+) -> std::result::Result<Self, Error> {
            Ok(self)
        }
    )+};
}

impl Serializer for Finite {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    held! {
        serialize_bool: bool,
        serialize_i8: i8,
        serialize_i16: i16,
        serialize_i32: i32,
        serialize_i64: i64,
        serialize_i128: i128,
        serialize_u8: u8,
        serialize_u16: u16,
        serialize_u32: u32,
        serialize_u64: u64,
        serialize_u128: u128,
        serialize_char: char,
        serialize_str: &str,
        serialize_bytes: &[u8],
        serialize_unit_struct: &'static str,
    }

    opened! {
        serialize_seq(Option<usize>),
        serialize_tuple(usize),
        serialize_tuple_struct(&'static str, usize),
        serialize_tuple_variant(&'static str, u32, &'static str, usize),
        serialize_map(Option<usize>),
        serialize_struct(&'static str, usize),
        serialize_struct_variant(&'static str, u32, &'static str, usize),
    }

    fn serialize_f32(self, held: f32) -> Result {
        self.serialize_f64(held.into())
    }

    fn serialize_f64(self, held: f64) -> Result {
        held.is_finite().then_some(()).ok_or(Error)
    }

    fn serialize_unit(self) -> Result {
        Ok(())
    }

    fn serialize_none(self) -> Result {
        Ok(())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, held: &T) -> Result {
        held.serialize(self)
    }

    fn serialize_unit_variant(self, _: &'static str, _: u32, _: &'static str) -> Result {
        Ok(())
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(self, _: &'static str, held: &T) -> Result {
        held.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        held: &T,
    ) -> Result {
        held.serialize(self)
    }
}

macro_rules! each {
    ($($opened:ident: $method:ident($($key:ty)?)),+ $(,)?) => {$(
        impl $opened for Finite {
            type Ok = ();
            type Error = Error;

            fn $method<T: Serialize + ?Sized>(&mut self, $(_: $key,)? held: &T) -> Result {
                held.serialize(Self)
            }

            fn end(self) -> Result {
                Ok(())
            }
        }
    )+};
}

each! {
    SerializeSeq: serialize_element(),
    SerializeTuple: serialize_element(),
    SerializeTupleStruct: serialize_field(),
    SerializeTupleVariant: serialize_field(),
    SerializeStruct: serialize_field(&'static str),
    SerializeStructVariant: serialize_field(&'static str),
}

impl SerializeMap for Finite {
    type Ok = ();
    type Error = Error;

    /// A key is a text, or `serde_json` has refused it.
    fn serialize_key<T: Serialize + ?Sized>(&mut self, _: &T) -> Result {
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, held: &T) -> Result {
        held.serialize(Self)
    }

    fn end(self) -> Result {
        Ok(())
    }
}
