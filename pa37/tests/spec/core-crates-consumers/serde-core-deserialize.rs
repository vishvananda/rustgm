#![no_std]
#![no_main]

use core::fmt::{self, Write};
use serde_core::de::{
    self, Deserialize, DeserializeSeed, Deserializer, EnumAccess, IntoDeserializer, MapAccess,
    SeqAccess, Unexpected, VariantAccess, Visitor,
};

#[link(name = "c")]
unsafe extern "C" {
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn abort() -> !;
}

struct Out {
    buf: [u8; 256],
    len: usize,
}

impl Out {
    fn flush(&mut self) {
        let mut done = 0;
        while done < self.len {
            let n = unsafe { write(1, self.buf.as_ptr().add(done), self.len - done) };
            if n <= 0 {
                unsafe { abort() }
            }
            done += n as usize;
        }
        self.len = 0;
    }
}

impl Write for Out {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            if self.len == self.buf.len() {
                self.flush();
            }
            self.buf[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { abort() }
}

#[unsafe(no_mangle)]
pub extern "C" fn main(_argc: i32, _argv: *const *const u8) -> i32 {
    let mut out = Out {
        buf: [0; 256],
        len: 0,
    };
    let status = match run(&mut out) {
        Ok(()) => 0,
        Err(fmt::Error) => 1,
    };
    out.flush();
    status
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseErr {
    Eof,
    Syntax,
    Overflow,
    MissingField(&'static str),
    UnknownField,
    InvalidType,
    InvalidValue,
    Custom,
}

impl fmt::Display for ParseErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Eof => f.write_str("eof"),
            Self::Syntax => f.write_str("syntax"),
            Self::Overflow => f.write_str("overflow"),
            Self::MissingField(name) => write!(f, "missing({name})"),
            Self::UnknownField => f.write_str("unknown_field"),
            Self::InvalidType => f.write_str("invalid_type"),
            Self::InvalidValue => f.write_str("invalid_value"),
            Self::Custom => f.write_str("custom"),
        }
    }
}

impl core::error::Error for ParseErr {}

impl de::Error for ParseErr {
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        Self::Custom
    }
    fn invalid_type(_unexp: Unexpected<'_>, _exp: &dyn de::Expected) -> Self {
        Self::InvalidType
    }
    fn invalid_value(_unexp: Unexpected<'_>, _exp: &dyn de::Expected) -> Self {
        Self::InvalidValue
    }
    fn missing_field(field: &'static str) -> Self {
        Self::MissingField(field)
    }
    fn unknown_field(_field: &str, _expected: &'static [&'static str]) -> Self {
        Self::UnknownField
    }
}

struct SimpleDe<'de> {
    input: &'de str,
}

impl<'de> SimpleDe<'de> {
    fn skip_ws(&mut self) {
        self.input = self.input.trim_start_matches([' ', '\t', '\n', '\r']);
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.input.as_bytes().first().copied()
    }

    fn eat(&mut self, expected: u8) -> Result<(), ParseErr> {
        self.skip_ws();
        match self.input.as_bytes().first().copied() {
            Some(b) if b == expected => {
                self.input = &self.input[1..];
                Ok(())
            }
            Some(_) => Err(ParseErr::Syntax),
            None => Err(ParseErr::Eof),
        }
    }

    fn parse_i64_raw(&mut self) -> Result<i64, ParseErr> {
        self.skip_ws();
        let bytes = self.input.as_bytes();
        let mut end = 0;
        if bytes.first() == Some(&b'-') {
            end = 1;
        }
        let start_digits = end;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end == start_digits {
            return Err(ParseErr::Syntax);
        }
        let token = &self.input[..end];
        self.input = &self.input[end..];
        token.parse::<i64>().map_err(|_| ParseErr::Overflow)
    }

    fn parse_str_raw(&mut self) -> Result<&'de str, ParseErr> {
        self.eat(b'"')?;
        let Some(end) = self.input.find('"') else {
            return Err(ParseErr::Eof);
        };
        let value = &self.input[..end];
        self.input = &self.input[end + 1..];
        Ok(value)
    }

    fn parse_ident_raw(&mut self) -> Result<&'de str, ParseErr> {
        self.skip_ws();
        let bytes = self.input.as_bytes();
        let mut end = 0;
        while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
            end += 1;
        }
        if end == 0 {
            return Err(ParseErr::Syntax);
        }
        let ident = &self.input[..end];
        self.input = &self.input[end..];
        Ok(ident)
    }
}

struct SeqDe<'a, 'de> {
    de: &'a mut SimpleDe<'de>,
    first: bool,
}

impl<'de> SeqAccess<'de> for SeqDe<'_, 'de> {
    type Error = ParseErr;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, ParseErr> {
        if self.de.peek() == Some(b']') {
            return Ok(None);
        }
        if !self.first {
            self.de.eat(b',')?;
        }
        self.first = false;
        seed.deserialize(&mut *self.de).map(Some)
    }
}

struct MapDe<'a, 'de> {
    de: &'a mut SimpleDe<'de>,
    first: bool,
}

impl<'de> MapAccess<'de> for MapDe<'_, 'de> {
    type Error = ParseErr;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, ParseErr> {
        if self.de.peek() == Some(b'}') {
            return Ok(None);
        }
        if !self.first {
            self.de.eat(b',')?;
        }
        self.first = false;
        let key = self.de.parse_ident_raw()?;
        self.de.eat(b':')?;
        seed.deserialize(serde_core::de::value::BorrowedStrDeserializer::new(key))
            .map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, ParseErr> {
        seed.deserialize(&mut *self.de)
    }
}

struct EnumDe<'a, 'de> {
    de: &'a mut SimpleDe<'de>,
}

impl<'de> EnumAccess<'de> for EnumDe<'_, 'de> {
    type Error = ParseErr;
    type Variant = Self;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), ParseErr> {
        let name = self.de.parse_ident_raw()?;
        let val = seed.deserialize(name.into_deserializer())?;
        Ok((val, self))
    }
}

impl<'de> VariantAccess<'de> for EnumDe<'_, 'de> {
    type Error = ParseErr;

    fn unit_variant(self) -> Result<(), ParseErr> {
        Ok(())
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, ParseErr> {
        self.de.eat(b'(')?;
        let value = seed.deserialize(&mut *self.de)?;
        self.de.eat(b')')?;
        Ok(value)
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, ParseErr> {
        self.de.eat(b'(')?;
        let value = visitor.visit_seq(ParenSeqDe {
            de: self.de,
            first: true,
        })?;
        self.de.eat(b')')?;
        Ok(value)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ParseErr> {
        self.de.deserialize_map(visitor)
    }
}

struct ParenSeqDe<'a, 'de> {
    de: &'a mut SimpleDe<'de>,
    first: bool,
}

impl<'de> SeqAccess<'de> for ParenSeqDe<'_, 'de> {
    type Error = ParseErr;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, ParseErr> {
        if self.de.peek() == Some(b')') {
            return Ok(None);
        }
        if !self.first {
            self.de.eat(b',')?;
        }
        self.first = false;
        seed.deserialize(&mut *self.de).map(Some)
    }
}

impl<'de> Deserializer<'de> for &mut SimpleDe<'de> {
    type Error = ParseErr;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        match self.peek() {
            Some(b'"') => self.deserialize_str(visitor),
            Some(b'[') => self.deserialize_seq(visitor),
            Some(b'{') => self.deserialize_map(visitor),
            Some(b'-' | b'0'..=b'9') => self.deserialize_i64(visitor),
            Some(b't' | b'f') => self.deserialize_bool(visitor),
            Some(_) => Err(ParseErr::Syntax),
            None => Err(ParseErr::Eof),
        }
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        let ident = self.parse_ident_raw()?;
        match ident {
            "true" => visitor.visit_bool(true),
            "false" => visitor.visit_bool(false),
            _ => Err(ParseErr::InvalidType),
        }
    }

    fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        let n = self.parse_i64_raw()?;
        let v = i8::try_from(n).map_err(|_| ParseErr::Overflow)?;
        visitor.visit_i8(v)
    }
    fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        let n = self.parse_i64_raw()?;
        let v = i16::try_from(n).map_err(|_| ParseErr::Overflow)?;
        visitor.visit_i16(v)
    }
    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        let n = self.parse_i64_raw()?;
        let v = i32::try_from(n).map_err(|_| ParseErr::Overflow)?;
        visitor.visit_i32(v)
    }
    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        visitor.visit_i64(self.parse_i64_raw()?)
    }
    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        let n = self.parse_i64_raw()?;
        let v = u8::try_from(n).map_err(|_| ParseErr::Overflow)?;
        visitor.visit_u8(v)
    }
    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        let n = self.parse_i64_raw()?;
        let v = u16::try_from(n).map_err(|_| ParseErr::Overflow)?;
        visitor.visit_u16(v)
    }
    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        let n = self.parse_i64_raw()?;
        let v = u32::try_from(n).map_err(|_| ParseErr::Overflow)?;
        visitor.visit_u32(v)
    }
    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        let n = self.parse_i64_raw()?;
        let v = u64::try_from(n).map_err(|_| ParseErr::Overflow)?;
        visitor.visit_u64(v)
    }
    fn deserialize_f32<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, ParseErr> {
        Err(ParseErr::InvalidType)
    }
    fn deserialize_f64<V: Visitor<'de>>(self, _visitor: V) -> Result<V::Value, ParseErr> {
        Err(ParseErr::InvalidType)
    }
    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        let s = self.parse_str_raw()?;
        let mut chars = s.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) => visitor.visit_char(c),
            _ => Err(ParseErr::InvalidValue),
        }
    }
    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        visitor.visit_borrowed_str(self.parse_str_raw()?)
    }
    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        self.deserialize_str(visitor)
    }
    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        visitor.visit_borrowed_bytes(self.parse_str_raw()?.as_bytes())
    }
    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        self.deserialize_bytes(visitor)
    }
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        self.skip_ws();
        if self.input.starts_with("none") {
            self.input = &self.input[4..];
            visitor.visit_none()
        } else {
            visitor.visit_some(self)
        }
    }
    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        self.eat(b'(')?;
        self.eat(b')')?;
        visitor.visit_unit()
    }
    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, ParseErr> {
        self.deserialize_unit(visitor)
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, ParseErr> {
        visitor.visit_newtype_struct(self)
    }
    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        self.eat(b'[')?;
        let val = visitor.visit_seq(SeqDe {
            de: self,
            first: true,
        })?;
        self.eat(b']')?;
        Ok(val)
    }
    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, ParseErr> {
        self.deserialize_seq(visitor)
    }
    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, ParseErr> {
        self.deserialize_seq(visitor)
    }
    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        self.eat(b'{')?;
        let val = visitor.visit_map(MapDe {
            de: self,
            first: true,
        })?;
        self.eat(b'}')?;
        Ok(val)
    }
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ParseErr> {
        self.deserialize_map(visitor)
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ParseErr> {
        visitor.visit_enum(EnumDe { de: self })
    }
    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        visitor.visit_borrowed_str(self.parse_ident_raw()?)
    }
    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ParseErr> {
        self.deserialize_any(visitor)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action<'a> {
    Idle,
    Jump(i32),
    Move(i32, i32),
    Label { name: &'a str, active: bool },
}

impl<'de> Deserialize<'de> for Action<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        enum Kind {
            Idle,
            Jump,
            Move,
            Label,
        }
        struct KindVis;
        impl<'de> Visitor<'de> for KindVis {
            type Value = Kind;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Action variant")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Kind, E> {
                match v {
                    "Idle" => Ok(Kind::Idle),
                    "Jump" => Ok(Kind::Jump),
                    "Move" => Ok(Kind::Move),
                    "Label" => Ok(Kind::Label),
                    other => Err(E::unknown_variant(
                        other,
                        &["Idle", "Jump", "Move", "Label"],
                    )),
                }
            }
        }
        impl<'de> Deserialize<'de> for Kind {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                d.deserialize_identifier(KindVis)
            }
        }

        struct LabelVis;
        impl<'de> Visitor<'de> for LabelVis {
            type Value = Action<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Label struct variant")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut name: Option<&'de str> = None;
                let mut active: Option<bool> = None;
                while let Some(key) = map.next_key::<&str>()? {
                    match key {
                        "name" => name = Some(map.next_value()?),
                        "active" => active = Some(map.next_value()?),
                        other => return Err(de::Error::unknown_field(other, &["name", "active"])),
                    }
                }
                let name = name.ok_or_else(|| de::Error::missing_field("name"))?;
                let active = active.ok_or_else(|| de::Error::missing_field("active"))?;
                Ok(Action::Label { name, active })
            }
        }

        struct ActionVis;
        impl<'de> Visitor<'de> for ActionVis {
            type Value = Action<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Action enum")
            }
            fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<Self::Value, A::Error> {
                let (kind, variant) = data.variant::<Kind>()?;
                match kind {
                    Kind::Idle => {
                        variant.unit_variant()?;
                        Ok(Action::Idle)
                    }
                    Kind::Jump => Ok(Action::Jump(variant.newtype_variant()?)),
                    Kind::Move => {
                        struct MoveVis;
                        impl<'de> Visitor<'de> for MoveVis {
                            type Value = (i32, i32);
                            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                                f.write_str("pair of i32")
                            }
                            fn visit_seq<S: SeqAccess<'de>>(
                                self,
                                mut seq: S,
                            ) -> Result<(i32, i32), S::Error> {
                                let x = seq
                                    .next_element()?
                                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                                let y = seq
                                    .next_element()?
                                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                                Ok((x, y))
                            }
                        }
                        let (x, y) = variant.tuple_variant(2, MoveVis)?;
                        Ok(Action::Move(x, y))
                    }
                    Kind::Label => variant.struct_variant(&["name", "active"], LabelVis),
                }
            }
        }

        deserializer.deserialize_enum("Action", &["Idle", "Jump", "Move", "Label"], ActionVis)
    }
}

struct SumSeed(i64);

impl<'de> DeserializeSeed<'de> for SumSeed {
    type Value = i64;
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<i64, D::Error> {
        struct Vis(i64);
        impl<'de> Visitor<'de> for Vis {
            type Value = i64;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("sequence of integers")
            }
            fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<i64, S::Error> {
                let mut acc = self.0;
                while let Some(v) = seq.next_element::<i64>()? {
                    acc += v;
                }
                Ok(acc)
            }
        }
        deserializer.deserialize_seq(Vis(self.0))
    }
}

fn decode<'de, T: Deserialize<'de>>(input: &'de str) -> Result<T, ParseErr> {
    let mut de = SimpleDe { input };
    let val = T::deserialize(&mut de)?;
    de.skip_ws();
    if !de.input.is_empty() {
        return Err(ParseErr::Syntax);
    }
    Ok(val)
}

fn run(out: &mut Out) -> fmt::Result {
    let arr: [i32; 4] = decode("[10, -20, 30, -40]").unwrap();
    let tup: (bool, u16, &str, Option<i8>) = decode("[true, 65000, \"core\", none]").unwrap();
    let some_val: Option<u32> = decode("12345").unwrap();
    writeln!(out, "arr: {arr:?}")?;
    writeln!(out, "tup: {tup:?}")?;
    writeln!(out, "some: {some_val:?}")?;

    for (label, text) in [
        ("idle", "Idle"),
        ("jump", "Jump(-17)"),
        ("move", "Move(3, -8)"),
        ("label", "Label { name: \"ok\", active: true }"),
        ("missing", "Label { name: \"only\" }"),
        ("unknown", "Label { extra: 1 }"),
        ("overflow", "Jump(9999999999999)"),
    ] {
        match decode::<Action<'_>>(text) {
            Ok(action) => writeln!(out, "{label}: OK({action:?})")?,
            Err(err) => writeln!(out, "{label}: ERR({err})")?,
        }
    }

    let mut de = SimpleDe {
        input: "[10, 20, 30, 40]",
    };
    let seeded = SumSeed(1000).deserialize(&mut de).unwrap();
    writeln!(out, "seeded_sum: {seeded}")?;
    Ok(())
}
