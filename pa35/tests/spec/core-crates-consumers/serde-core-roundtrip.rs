#![no_std]
#![no_main]

use core::fmt::{self, Write};
use serde_core::de::{self, Deserialize, Deserializer, SeqAccess, Visitor};
use serde_core::ser::{self, Serialize, SerializeSeq, SerializeStruct, Serializer};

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
struct CodecErr(&'static str);

impl fmt::Display for CodecErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl core::error::Error for CodecErr {}

impl ser::Error for CodecErr {
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        Self("ser")
    }
}

impl de::Error for CodecErr {
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        Self("de")
    }
}

struct CompactSer {
    buf: [u8; 512],
    len: usize,
    ibuf: itoa::Buffer,
}

impl CompactSer {
    fn new() -> Self {
        Self {
            buf: [0; 512],
            len: 0,
            ibuf: itoa::Buffer::new(),
        }
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }

    fn push(&mut self, s: &str) -> Result<(), CodecErr> {
        let b = s.as_bytes();
        if self.len + b.len() > self.buf.len() {
            return Err(CodecErr("full"));
        }
        self.buf[self.len..self.len + b.len()].copy_from_slice(b);
        self.len += b.len();
        Ok(())
    }

    fn push_int<I: itoa::Integer>(&mut self, v: I) -> Result<(), CodecErr> {
        let s = self.ibuf.format(v);
        let bytes = s.as_bytes();
        if self.len + bytes.len() > self.buf.len() {
            return Err(CodecErr("full"));
        }
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        self.push(";")
    }
}

struct FieldSer<'a>(&'a mut CompactSer);

impl SerializeSeq for FieldSer<'_> {
    type Ok = ();
    type Error = CodecErr;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), CodecErr> {
        value.serialize(&mut *self.0)
    }
    fn end(self) -> Result<(), CodecErr> {
        Ok(())
    }
}

impl SerializeStruct for FieldSer<'_> {
    type Ok = ();
    type Error = CodecErr;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        _key: &'static str,
        value: &T,
    ) -> Result<(), CodecErr> {
        value.serialize(&mut *self.0)
    }
    fn end(self) -> Result<(), CodecErr> {
        Ok(())
    }
}

impl<'a> Serializer for &'a mut CompactSer {
    type Ok = ();
    type Error = CodecErr;
    type SerializeSeq = FieldSer<'a>;
    type SerializeTuple = ser::Impossible<(), CodecErr>;
    type SerializeTupleStruct = ser::Impossible<(), CodecErr>;
    type SerializeTupleVariant = ser::Impossible<(), CodecErr>;
    type SerializeMap = ser::Impossible<(), CodecErr>;
    type SerializeStruct = FieldSer<'a>;
    type SerializeStructVariant = ser::Impossible<(), CodecErr>;

    fn serialize_bool(self, v: bool) -> Result<(), CodecErr> {
        self.push(if v { "1;" } else { "0;" })
    }
    fn serialize_i8(self, v: i8) -> Result<(), CodecErr> {
        self.push_int(v)
    }
    fn serialize_i16(self, v: i16) -> Result<(), CodecErr> {
        self.push_int(v)
    }
    fn serialize_i32(self, v: i32) -> Result<(), CodecErr> {
        self.push_int(v)
    }
    fn serialize_i64(self, v: i64) -> Result<(), CodecErr> {
        self.push_int(v)
    }
    fn serialize_u8(self, v: u8) -> Result<(), CodecErr> {
        self.push_int(v)
    }
    fn serialize_u16(self, v: u16) -> Result<(), CodecErr> {
        self.push_int(v)
    }
    fn serialize_u32(self, v: u32) -> Result<(), CodecErr> {
        self.push_int(v)
    }
    fn serialize_u64(self, v: u64) -> Result<(), CodecErr> {
        self.push_int(v)
    }
    fn serialize_f32(self, _: f32) -> Result<(), CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_f64(self, _: f64) -> Result<(), CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_char(self, _: char) -> Result<(), CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_str(self, v: &str) -> Result<(), CodecErr> {
        self.push_int(v.len())?;
        self.push(v)?;
        self.push(";")
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<(), CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_none(self) -> Result<(), CodecErr> {
        self.push("N;")
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), CodecErr> {
        self.push("S;")?;
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), CodecErr> {
        Ok(())
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<(), CodecErr> {
        Ok(())
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<(), CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<(), CodecErr> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<(), CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<FieldSer<'a>, CodecErr> {
        let len = len.ok_or(CodecErr("no_len"))?;
        self.push_int(len)?;
        Ok(FieldSer(self))
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn serialize_struct(self, _: &'static str, _: usize) -> Result<FieldSer<'a>, CodecErr> {
        Ok(FieldSer(self))
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, CodecErr> {
        Err(CodecErr("unsupported"))
    }
    fn collect_str<T: ?Sized + fmt::Display>(self, _: &T) -> Result<(), CodecErr> {
        Err(CodecErr("unsupported"))
    }
}

struct CompactDe<'de> {
    rest: &'de str,
}

impl<'de> CompactDe<'de> {
    fn next_token(&mut self) -> Result<&'de str, CodecErr> {
        let Some(pos) = self.rest.find(';') else {
            return Err(CodecErr("eof"));
        };
        let token = &self.rest[..pos];
        self.rest = &self.rest[pos + 1..];
        Ok(token)
    }

    fn next_str(&mut self) -> Result<&'de str, CodecErr> {
        let len: usize = self.next_token()?.parse().map_err(|_| CodecErr("len"))?;
        if self.rest.len() < len + 1 || self.rest.as_bytes()[len] != b';' {
            return Err(CodecErr("truncated_str"));
        }
        let s = &self.rest[..len];
        self.rest = &self.rest[len + 1..];
        Ok(s)
    }
}

struct CountedSeq<'a, 'de> {
    de: &'a mut CompactDe<'de>,
    remaining: usize,
}

impl<'de> SeqAccess<'de> for CountedSeq<'_, 'de> {
    type Error = CodecErr;
    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, CodecErr> {
        if self.remaining == 0 {
            return Ok(None);
        }
        self.remaining -= 1;
        seed.deserialize(&mut *self.de).map(Some)
    }
}

impl<'de> Deserializer<'de> for &mut CompactDe<'de> {
    type Error = CodecErr;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, CodecErr> {
        Err(CodecErr("any"))
    }
    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        match self.next_token()? {
            "0" => visitor.visit_bool(false),
            "1" => visitor.visit_bool(true),
            _ => Err(CodecErr("bool")),
        }
    }
    fn deserialize_i8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_i8(self.next_token()?.parse().map_err(|_| CodecErr("i8"))?)
    }
    fn deserialize_i16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_i16(self.next_token()?.parse().map_err(|_| CodecErr("i16"))?)
    }
    fn deserialize_i32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_i32(self.next_token()?.parse().map_err(|_| CodecErr("i32"))?)
    }
    fn deserialize_i64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_i64(self.next_token()?.parse().map_err(|_| CodecErr("i64"))?)
    }
    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_u8(self.next_token()?.parse().map_err(|_| CodecErr("u8"))?)
    }
    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_u16(self.next_token()?.parse().map_err(|_| CodecErr("u16"))?)
    }
    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_u32(self.next_token()?.parse().map_err(|_| CodecErr("u32"))?)
    }
    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_u64(self.next_token()?.parse().map_err(|_| CodecErr("u64"))?)
    }
    fn deserialize_f32<V: Visitor<'de>>(self, _: V) -> Result<V::Value, CodecErr> {
        Err(CodecErr("f32"))
    }
    fn deserialize_f64<V: Visitor<'de>>(self, _: V) -> Result<V::Value, CodecErr> {
        Err(CodecErr("f64"))
    }
    fn deserialize_char<V: Visitor<'de>>(self, _: V) -> Result<V::Value, CodecErr> {
        Err(CodecErr("char"))
    }
    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_borrowed_str(self.next_str()?)
    }
    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        self.deserialize_str(visitor)
    }
    fn deserialize_bytes<V: Visitor<'de>>(self, _: V) -> Result<V::Value, CodecErr> {
        Err(CodecErr("bytes"))
    }
    fn deserialize_byte_buf<V: Visitor<'de>>(self, _: V) -> Result<V::Value, CodecErr> {
        Err(CodecErr("byte_buf"))
    }
    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        match self.next_token()? {
            "N" => visitor.visit_none(),
            "S" => visitor.visit_some(self),
            _ => Err(CodecErr("option")),
        }
    }
    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        visitor.visit_unit()
    }
    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, CodecErr> {
        visitor.visit_unit()
    }
    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, CodecErr> {
        visitor.visit_newtype_struct(self)
    }
    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, CodecErr> {
        let len: usize = self
            .next_token()?
            .parse()
            .map_err(|_| CodecErr("seq_len"))?;
        visitor.visit_seq(CountedSeq {
            de: self,
            remaining: len,
        })
    }
    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, CodecErr> {
        visitor.visit_seq(CountedSeq {
            de: self,
            remaining: len,
        })
    }
    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, CodecErr> {
        self.deserialize_tuple(len, visitor)
    }
    fn deserialize_map<V: Visitor<'de>>(self, _: V) -> Result<V::Value, CodecErr> {
        Err(CodecErr("map"))
    }
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, CodecErr> {
        visitor.visit_seq(CountedSeq {
            de: self,
            remaining: fields.len(),
        })
    }
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, CodecErr> {
        Err(CodecErr("enum"))
    }
    fn deserialize_identifier<V: Visitor<'de>>(self, _: V) -> Result<V::Value, CodecErr> {
        Err(CodecErr("ident"))
    }
    fn deserialize_ignored_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, CodecErr> {
        Err(CodecErr("ignored"))
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Packet<'a> {
    id: u64,
    delta: i64,
    label: &'a str,
    note: Option<&'a str>,
    flag: bool,
    code: i16,
}

impl Serialize for Packet<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Packet", 6)?;
        st.serialize_field("id", &self.id)?;
        st.serialize_field("delta", &self.delta)?;
        st.serialize_field("label", &self.label)?;
        st.serialize_field("note", &self.note)?;
        st.serialize_field("flag", &self.flag)?;
        st.serialize_field("code", &self.code)?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for Packet<'de> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Vis;
        impl<'de> Visitor<'de> for Vis {
            type Value = Packet<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Packet")
            }
            fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Packet<'de>, S::Error> {
                let id = seq.next_element()?.ok_or_else(|| de::Error::custom("id"))?;
                let delta = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::custom("delta"))?;
                let label = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::custom("label"))?;
                let note = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::custom("note"))?;
                let flag = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::custom("flag"))?;
                let code = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::custom("code"))?;
                Ok(Packet {
                    id,
                    delta,
                    label,
                    note,
                    flag,
                    code,
                })
            }
        }
        d.deserialize_struct(
            "Packet",
            &["id", "delta", "label", "note", "flag", "code"],
            Vis,
        )
    }
}

fn run(out: &mut Out) -> fmt::Result {
    let cases = [
        Packet {
            id: 0,
            delta: i64::MIN,
            label: "alpha;beta",
            note: None,
            flag: false,
            code: -32768,
        },
        Packet {
            id: u64::MAX,
            delta: i64::MAX,
            label: "",
            note: Some("with;semicolons;inside"),
            flag: true,
            code: 32767,
        },
        Packet {
            id: 42_000_000,
            delta: -123_456_789,
            label: "core-crates",
            note: Some("itoa+serde_core"),
            flag: true,
            code: 0,
        },
    ];
    for (idx, packet) in cases.iter().enumerate() {
        let mut ser = CompactSer::new();
        packet.serialize(&mut ser).unwrap();
        let wire = ser.as_str();
        let mut de = CompactDe { rest: wire };
        let decoded = Packet::deserialize(&mut de).unwrap();
        assert_eq!(*packet, decoded);
        assert!(de.rest.is_empty());
        writeln!(out, "case[{idx}]: eq=true wire={wire}")?;
    }
    let mut bad = CompactDe {
        rest: "1;2;10;short;",
    };
    writeln!(out, "truncated: {:?}", Packet::deserialize(&mut bad))?;
    Ok(())
}
