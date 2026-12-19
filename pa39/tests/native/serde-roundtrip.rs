//! Real `serde_derive` output through a token-stream data format written
//! here: every value serializes to tokens, prints them, and deserializes
//! back to an equal value.
use serde::de::{
    self, DeserializeSeed, EnumAccess, IntoDeserializer, MapAccess, SeqAccess, VariantAccess,
    Visitor,
};
use serde::ser::{self, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Bool(bool),
    Signed(i64),
    Unsigned(u64),
    Float(f64),
    Char(char),
    Str(String),
    Unit,
    None,
    Some,
    Seq,
    SeqEnd,
    Map,
    MapEnd,
    Variant(String),
}

#[derive(Debug)]
struct Error(String);
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl ser::Error for Error {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Error(message.to_string())
    }
}
impl de::Error for Error {
    fn custom<T: fmt::Display>(message: T) -> Self {
        Error(message.to_string())
    }
}

// Serialization -------------------------------------------------------------
#[derive(Default)]
struct Serializer {
    tokens: Vec<Token>,
}

impl<'a> ser::Serializer for &'a mut Serializer {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = Self;
    type SerializeTuple = Self;
    type SerializeTupleStruct = Self;
    type SerializeTupleVariant = Self;
    type SerializeMap = Self;
    type SerializeStruct = Self;
    type SerializeStructVariant = Self;

    fn serialize_bool(self, v: bool) -> Result<(), Error> {
        self.tokens.push(Token::Bool(v));
        Ok(())
    }
    fn serialize_i8(self, v: i8) -> Result<(), Error> {
        self.serialize_i64(i64::from(v))
    }
    fn serialize_i16(self, v: i16) -> Result<(), Error> {
        self.serialize_i64(i64::from(v))
    }
    fn serialize_i32(self, v: i32) -> Result<(), Error> {
        self.serialize_i64(i64::from(v))
    }
    fn serialize_i64(self, v: i64) -> Result<(), Error> {
        self.tokens.push(Token::Signed(v));
        Ok(())
    }
    fn serialize_u8(self, v: u8) -> Result<(), Error> {
        self.serialize_u64(u64::from(v))
    }
    fn serialize_u16(self, v: u16) -> Result<(), Error> {
        self.serialize_u64(u64::from(v))
    }
    fn serialize_u32(self, v: u32) -> Result<(), Error> {
        self.serialize_u64(u64::from(v))
    }
    fn serialize_u64(self, v: u64) -> Result<(), Error> {
        self.tokens.push(Token::Unsigned(v));
        Ok(())
    }
    fn serialize_f32(self, v: f32) -> Result<(), Error> {
        self.serialize_f64(f64::from(v))
    }
    fn serialize_f64(self, v: f64) -> Result<(), Error> {
        self.tokens.push(Token::Float(v));
        Ok(())
    }
    fn serialize_char(self, v: char) -> Result<(), Error> {
        self.tokens.push(Token::Char(v));
        Ok(())
    }
    fn serialize_str(self, v: &str) -> Result<(), Error> {
        self.tokens.push(Token::Str(v.to_owned()));
        Ok(())
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<(), Error> {
        self.tokens.push(Token::Seq);
        for byte in v {
            self.tokens.push(Token::Unsigned(u64::from(*byte)));
        }
        self.tokens.push(Token::SeqEnd);
        Ok(())
    }
    fn serialize_none(self) -> Result<(), Error> {
        self.tokens.push(Token::None);
        Ok(())
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), Error> {
        self.tokens.push(Token::Some);
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), Error> {
        self.tokens.push(Token::Unit);
        Ok(())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
        self.serialize_unit()
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<(), Error> {
        self.tokens.push(Token::Variant(variant.to_owned()));
        self.tokens.push(Token::Unit);
        Ok(())
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.tokens.push(Token::Variant(variant.to_owned()));
        value.serialize(self)
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self, Error> {
        self.tokens.push(Token::Seq);
        Ok(self)
    }
    fn serialize_tuple(self, len: usize) -> Result<Self, Error> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_struct(self, _name: &'static str, len: usize) -> Result<Self, Error> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self, Error> {
        self.tokens.push(Token::Variant(variant.to_owned()));
        self.serialize_seq(Some(len))
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Self, Error> {
        self.tokens.push(Token::Map);
        Ok(self)
    }
    fn serialize_struct(self, _name: &'static str, len: usize) -> Result<Self, Error> {
        self.serialize_map(Some(len))
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self, Error> {
        self.tokens.push(Token::Variant(variant.to_owned()));
        self.serialize_map(Some(len))
    }
}

macro_rules! sequence {
    ($($trait:ident :: $method:ident),*) => {$(
        impl ser::$trait for &mut Serializer {
            type Ok = ();
            type Error = Error;
            fn $method<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Error> {
                value.serialize(&mut **self)
            }
            fn end(self) -> Result<(), Error> {
                self.tokens.push(Token::SeqEnd);
                Ok(())
            }
        }
    )*};
}
sequence!(
    SerializeSeq::serialize_element,
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field
);

impl ser::SerializeMap for &mut Serializer {
    type Ok = ();
    type Error = Error;
    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), Error> {
        key.serialize(&mut **self)
    }
    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }
    fn end(self) -> Result<(), Error> {
        self.tokens.push(Token::MapEnd);
        Ok(())
    }
}

macro_rules! fields {
    ($($trait:ident),*) => {$(
        impl ser::$trait for &mut Serializer {
            type Ok = ();
            type Error = Error;
            fn serialize_field<T: ?Sized + Serialize>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> Result<(), Error> {
                self.tokens.push(Token::Str(key.to_owned()));
                value.serialize(&mut **self)
            }
            fn end(self) -> Result<(), Error> {
                self.tokens.push(Token::MapEnd);
                Ok(())
            }
        }
    )*};
}
fields!(SerializeStruct, SerializeStructVariant);

// Deserialization ------------------------------------------------------------
struct Deserializer<'de> {
    tokens: &'de [Token],
}

impl<'de> Deserializer<'de> {
    fn next(&mut self) -> Result<&'de Token, Error> {
        let (first, rest) = self
            .tokens
            .split_first()
            .ok_or_else(|| Error("unexpected end of tokens".to_owned()))?;
        self.tokens = rest;
        Ok(first)
    }
    fn peek(&self) -> Option<&'de Token> {
        self.tokens.first()
    }
    fn expect(&mut self, token: &Token) -> Result<(), Error> {
        let found = self.next()?;
        if found == token {
            Ok(())
        } else {
            Err(Error(format!("expected {token:?}, found {found:?}")))
        }
    }
}

impl<'de> de::Deserializer<'de> for &mut Deserializer<'de> {
    type Error = Error;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.next()? {
            Token::Bool(v) => visitor.visit_bool(*v),
            Token::Signed(v) => visitor.visit_i64(*v),
            Token::Unsigned(v) => visitor.visit_u64(*v),
            Token::Float(v) => visitor.visit_f64(*v),
            Token::Char(v) => visitor.visit_char(*v),
            Token::Str(v) => visitor.visit_borrowed_str(v),
            Token::Unit => visitor.visit_unit(),
            Token::None => visitor.visit_none(),
            Token::Some => visitor.visit_some(self),
            Token::Seq => {
                let value = visitor.visit_seq(Elements { de: &mut *self, end: Token::SeqEnd })?;
                self.expect(&Token::SeqEnd)?;
                Ok(value)
            }
            Token::Map => {
                let value = visitor.visit_map(Elements { de: &mut *self, end: Token::MapEnd })?;
                self.expect(&Token::MapEnd)?;
                Ok(value)
            }
            token => Err(Error(format!("unexpected {token:?}"))),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_enum(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map struct identifier ignored_any
    }
}

struct Elements<'a, 'de> {
    de: &'a mut Deserializer<'de>,
    end: Token,
}

impl<'de> SeqAccess<'de> for Elements<'_, 'de> {
    type Error = Error;
    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Error> {
        if self.de.peek() == Some(&self.end) {
            return Ok(None);
        }
        seed.deserialize(&mut *self.de).map(Some)
    }
}

impl<'de> MapAccess<'de> for Elements<'_, 'de> {
    type Error = Error;
    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, Error> {
        if self.de.peek() == Some(&self.end) {
            return Ok(None);
        }
        seed.deserialize(&mut *self.de).map(Some)
    }
    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
        seed.deserialize(&mut *self.de)
    }
}

impl<'de> EnumAccess<'de> for &mut Deserializer<'de> {
    type Error = Error;
    type Variant = Self;
    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self), Error> {
        let Token::Variant(name) = self.next()? else {
            return Err(Error("expected a variant".to_owned()));
        };
        let value = seed.deserialize(name.as_str().into_deserializer())?;
        Ok((value, self))
    }
}

impl<'de> VariantAccess<'de> for &mut Deserializer<'de> {
    type Error = Error;
    fn unit_variant(self) -> Result<(), Error> {
        self.expect(&Token::Unit)
    }
    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Error> {
        seed.deserialize(self)
    }
    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, Error> {
        de::Deserializer::deserialize_any(self, visitor)
    }
    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        de::Deserializer::deserialize_any(self, visitor)
    }
}

// Types the real derives implement -------------------------------------------
#[derive(Debug, PartialEq, serde_derive::Serialize, serde_derive::Deserialize)]
struct Config {
    name: String,
    #[serde(rename = "level")]
    verbosity: u8,
    ratio: f64,
    tags: Vec<String>,
    limit: Option<u32>,
    #[serde(default)]
    extra: Option<i64>,
    #[serde(skip)]
    cached: u32,
    mode: Mode,
    pairs: Vec<(char, bool)>,
    inner: Inner,
    nothing: Nothing,
}

#[derive(Debug, PartialEq, serde_derive::Serialize, serde_derive::Deserialize)]
struct Inner(i16, String);

#[derive(Debug, PartialEq, serde_derive::Serialize, serde_derive::Deserialize)]
struct Nothing;

#[derive(Debug, PartialEq, serde_derive::Serialize, serde_derive::Deserialize)]
enum Mode {
    Off,
    Fixed(u16),
    Range(i8, i8),
    Named {
        low: u8,
        #[serde(rename = "hi")]
        high: u8,
    },
}

#[derive(Debug, PartialEq, serde_derive::Serialize, serde_derive::Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Wrapper<T> {
    first_value: T,
    second_value: Vec<T>,
}

#[derive(Debug, PartialEq, serde_derive::Serialize, serde_derive::Deserialize)]
struct Borrowed<'a> {
    #[serde(borrow)]
    text: &'a str,
    count: usize,
}

fn tokens<T: Serialize>(value: &T) -> Vec<Token> {
    let mut serializer = Serializer::default();
    match value.serialize(&mut serializer) {
        Ok(()) => serializer.tokens,
        Err(error) => panic!("serialize: {error}"),
    }
}

fn round_trip<'de, T>(label: &str, value: &T, tokens: &'de [Token]) -> T
where
    T: Serialize + de::Deserialize<'de> + PartialEq + fmt::Debug,
{
    println!("{label}: {tokens:?}");
    let mut deserializer = Deserializer { tokens };
    let back = match T::deserialize(&mut deserializer) {
        Ok(back) => back,
        Err(error) => panic!("deserialize {label}: {error}"),
    };
    assert!(deserializer.tokens.is_empty(), "{label}: tokens remain");
    println!("{label} back: {back:?} equal={}", back == *value);
    back
}

// For a variant with no fields, the generated visitor maps an empty
// field enum through a closure with an empty match.
#[derive(serde_derive::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Subject {
    Catalog {},
    Card { id: u16 },
}

fn check_subjects() {
    let mut tokens = vec![
        Token::Map,
        Token::Str("kind".to_owned()),
        Token::Str("catalog".to_owned()),
        Token::MapEnd,
    ];
    let read = |input: &[Token]| {
        <Subject as de::Deserialize>::deserialize(&mut Deserializer { tokens: input })
    };
    assert!(matches!(read(&tokens), Ok(Subject::Catalog {})));
    tokens.insert(3, Token::Str("id".to_owned()));
    tokens.insert(4, Token::Unsigned(42));
    assert!(read(&tokens).is_err());
    tokens[2] = Token::Str("card".to_owned());
    assert!(matches!(read(&tokens), Ok(Subject::Card { id: 42 })));
}

fn main() {
    check_subjects();
    let config = Config {
        name: "probe".to_owned(),
        verbosity: 3,
        ratio: 0.5,
        tags: vec!["a".to_owned(), "b c".to_owned()],
        limit: Some(10),
        extra: None,
        cached: 0,
        mode: Mode::Named { low: 1, high: 9 },
        pairs: vec![('x', true), ('y', false)],
        inner: Inner(-4, "in".to_owned()),
        nothing: Nothing,
    };
    let config_tokens = tokens(&config);
    round_trip("config", &config, &config_tokens);

    for mode in [Mode::Off, Mode::Fixed(7), Mode::Range(-1, 1)] {
        let mode_tokens = tokens(&mode);
        round_trip("mode", &mode, &mode_tokens);
    }

    let wrapper = Wrapper { first_value: 2u8, second_value: vec![3, 4] };
    let wrapper_tokens = tokens(&wrapper);
    round_trip("wrapper", &wrapper, &wrapper_tokens);

    let source = String::from("borrowed text");
    let borrowed = Borrowed { text: &source, count: 2 };
    let borrowed_tokens = tokens(&borrowed);
    let back = round_trip("borrowed", &borrowed, &borrowed_tokens);
    println!("borrowed points into tokens: {}", back.text.as_ptr() != source.as_ptr());

    // A missing default field, an unknown field and a skipped field.
    let mut edited = config_tokens.clone();
    let extra = edited
        .iter()
        .position(|token| *token == Token::Str("extra".to_owned()))
        .unwrap_or(0);
    edited.drain(extra..extra + 2);
    edited.insert(1, Token::Str("unknown".to_owned()));
    edited.insert(2, Token::Bool(true));
    let mut deserializer = Deserializer { tokens: &edited };
    match <Config as de::Deserialize>::deserialize(&mut deserializer) {
        Ok(value) => println!("edited back: equal={}", value == config),
        Err(error) => println!("edited error: {error}"),
    }

    // A missing required field is reported by the derive's own message.
    let mut missing = config_tokens[..3].to_vec();
    missing.push(Token::MapEnd);
    let mut deserializer = Deserializer { tokens: &missing };
    match <Config as de::Deserialize>::deserialize(&mut deserializer) {
        Ok(_) => println!("missing: accepted"),
        Err(error) => println!("missing error: {error}"),
    }
}
