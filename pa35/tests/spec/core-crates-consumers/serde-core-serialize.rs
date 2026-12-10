#![no_std]
#![no_main]

use core::fmt::{self, Write};
use serde_core::ser::{
    self, Serialize, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
    SerializeTuple, SerializeTupleStruct, SerializeTupleVariant, Serializer,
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

#[derive(Debug)]
struct FixedErr(&'static str);

impl fmt::Display for FixedErr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl core::error::Error for FixedErr {}

impl ser::Error for FixedErr {
    fn custom<T: fmt::Display>(_msg: T) -> Self {
        Self("custom")
    }
}

struct FixedBuf {
    data: [u8; 1024],
    len: usize,
}

impl FixedBuf {
    fn new() -> Self {
        Self {
            data: [0; 1024],
            len: 0,
        }
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.data[..self.len]).unwrap_or("<utf8>")
    }

    fn push_str(&mut self, s: &str) -> Result<(), FixedErr> {
        let bytes = s.as_bytes();
        if self.len + bytes.len() > self.data.len() {
            return Err(FixedErr("overflow"));
        }
        self.data[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        Ok(())
    }
}

impl Write for FixedBuf {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.push_str(s).map_err(|_| fmt::Error)
    }
}

struct TextSer<'a> {
    out: &'a mut FixedBuf,
}

struct SeqSer<'a, 'b> {
    ser: &'a mut TextSer<'b>,
    first: bool,
    close: &'static str,
}

impl<'a, 'b> SeqSer<'a, 'b> {
    fn sep(&mut self) -> Result<(), FixedErr> {
        if !self.first {
            self.ser.out.push_str(",")?;
        }
        self.first = false;
        Ok(())
    }
}

impl<'a, 'b> SerializeSeq for SeqSer<'a, 'b> {
    type Ok = ();
    type Error = FixedErr;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), FixedErr> {
        self.sep()?;
        value.serialize(&mut *self.ser)
    }
    fn end(self) -> Result<(), FixedErr> {
        self.ser.out.push_str(self.close)
    }
}

impl<'a, 'b> SerializeTuple for SeqSer<'a, 'b> {
    type Ok = ();
    type Error = FixedErr;
    fn serialize_element<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), FixedErr> {
        self.sep()?;
        value.serialize(&mut *self.ser)
    }
    fn end(self) -> Result<(), FixedErr> {
        self.ser.out.push_str(self.close)
    }
}

impl<'a, 'b> SerializeTupleStruct for SeqSer<'a, 'b> {
    type Ok = ();
    type Error = FixedErr;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), FixedErr> {
        self.sep()?;
        value.serialize(&mut *self.ser)
    }
    fn end(self) -> Result<(), FixedErr> {
        self.ser.out.push_str(self.close)
    }
}

impl<'a, 'b> SerializeTupleVariant for SeqSer<'a, 'b> {
    type Ok = ();
    type Error = FixedErr;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), FixedErr> {
        self.sep()?;
        value.serialize(&mut *self.ser)
    }
    fn end(self) -> Result<(), FixedErr> {
        self.ser.out.push_str(self.close)
    }
}

impl<'a, 'b> SerializeMap for SeqSer<'a, 'b> {
    type Ok = ();
    type Error = FixedErr;
    fn serialize_key<T: ?Sized + Serialize>(&mut self, key: &T) -> Result<(), FixedErr> {
        self.sep()?;
        key.serialize(&mut *self.ser)?;
        self.ser.out.push_str("=")
    }
    fn serialize_value<T: ?Sized + Serialize>(&mut self, value: &T) -> Result<(), FixedErr> {
        value.serialize(&mut *self.ser)
    }
    fn end(self) -> Result<(), FixedErr> {
        self.ser.out.push_str(self.close)
    }
}

impl<'a, 'b> SerializeStruct for SeqSer<'a, 'b> {
    type Ok = ();
    type Error = FixedErr;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), FixedErr> {
        self.sep()?;
        self.ser.out.push_str(key)?;
        self.ser.out.push_str(":")?;
        value.serialize(&mut *self.ser)
    }
    fn end(self) -> Result<(), FixedErr> {
        self.ser.out.push_str(self.close)
    }
}

impl<'a, 'b> SerializeStructVariant for SeqSer<'a, 'b> {
    type Ok = ();
    type Error = FixedErr;
    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), FixedErr> {
        self.sep()?;
        self.ser.out.push_str(key)?;
        self.ser.out.push_str(":")?;
        value.serialize(&mut *self.ser)
    }
    fn end(self) -> Result<(), FixedErr> {
        self.ser.out.push_str(self.close)
    }
}

impl<'a, 'b> Serializer for &'a mut TextSer<'b> {
    type Ok = ();
    type Error = FixedErr;
    type SerializeSeq = SeqSer<'a, 'b>;
    type SerializeTuple = SeqSer<'a, 'b>;
    type SerializeTupleStruct = SeqSer<'a, 'b>;
    type SerializeTupleVariant = SeqSer<'a, 'b>;
    type SerializeMap = SeqSer<'a, 'b>;
    type SerializeStruct = SeqSer<'a, 'b>;
    type SerializeStructVariant = SeqSer<'a, 'b>;

    fn serialize_bool(self, v: bool) -> Result<(), FixedErr> {
        self.out.push_str(if v { "true" } else { "false" })
    }
    fn serialize_i8(self, v: i8) -> Result<(), FixedErr> {
        self.serialize_i64(i64::from(v))
    }
    fn serialize_i16(self, v: i16) -> Result<(), FixedErr> {
        self.serialize_i64(i64::from(v))
    }
    fn serialize_i32(self, v: i32) -> Result<(), FixedErr> {
        self.serialize_i64(i64::from(v))
    }
    fn serialize_i64(self, v: i64) -> Result<(), FixedErr> {
        write!(self.out, "{v}").map_err(|_| FixedErr("overflow"))
    }
    fn serialize_u8(self, v: u8) -> Result<(), FixedErr> {
        self.serialize_u64(u64::from(v))
    }
    fn serialize_u16(self, v: u16) -> Result<(), FixedErr> {
        self.serialize_u64(u64::from(v))
    }
    fn serialize_u32(self, v: u32) -> Result<(), FixedErr> {
        self.serialize_u64(u64::from(v))
    }
    fn serialize_u64(self, v: u64) -> Result<(), FixedErr> {
        write!(self.out, "{v}").map_err(|_| FixedErr("overflow"))
    }
    fn serialize_f32(self, v: f32) -> Result<(), FixedErr> {
        write!(self.out, "{v}").map_err(|_| FixedErr("overflow"))
    }
    fn serialize_f64(self, v: f64) -> Result<(), FixedErr> {
        write!(self.out, "{v}").map_err(|_| FixedErr("overflow"))
    }
    fn serialize_char(self, v: char) -> Result<(), FixedErr> {
        write!(self.out, "'{v}'").map_err(|_| FixedErr("overflow"))
    }
    fn serialize_str(self, v: &str) -> Result<(), FixedErr> {
        self.out.push_str("\"")?;
        self.out.push_str(v)?;
        self.out.push_str("\"")
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<(), FixedErr> {
        self.out.push_str("b[")?;
        for (i, &b) in v.iter().enumerate() {
            if i > 0 {
                self.out.push_str(",")?;
            }
            write!(self.out, "{b:02x}").map_err(|_| FixedErr("overflow"))?;
        }
        self.out.push_str("]")
    }
    fn serialize_none(self) -> Result<(), FixedErr> {
        self.out.push_str("None")
    }
    fn serialize_some<T: ?Sized + Serialize>(self, value: &T) -> Result<(), FixedErr> {
        self.out.push_str("Some(")?;
        value.serialize(&mut *self)?;
        self.out.push_str(")")
    }
    fn serialize_unit(self) -> Result<(), FixedErr> {
        self.out.push_str("()")
    }
    fn serialize_unit_struct(self, name: &'static str) -> Result<(), FixedErr> {
        self.out.push_str(name)
    }
    fn serialize_unit_variant(
        self,
        name: &'static str,
        _idx: u32,
        variant: &'static str,
    ) -> Result<(), FixedErr> {
        self.out.push_str(name)?;
        self.out.push_str("::")?;
        self.out.push_str(variant)
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        value: &T,
    ) -> Result<(), FixedErr> {
        self.out.push_str(name)?;
        self.out.push_str("(")?;
        value.serialize(&mut *self)?;
        self.out.push_str(")")
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        name: &'static str,
        _idx: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<(), FixedErr> {
        self.out.push_str(name)?;
        self.out.push_str("::")?;
        self.out.push_str(variant)?;
        self.out.push_str("(")?;
        value.serialize(&mut *self)?;
        self.out.push_str(")")
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, FixedErr> {
        self.out.push_str("[")?;
        Ok(SeqSer {
            ser: self,
            first: true,
            close: "]",
        })
    }
    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, FixedErr> {
        self.out.push_str("(")?;
        Ok(SeqSer {
            ser: self,
            first: true,
            close: ")",
        })
    }
    fn serialize_tuple_struct(
        self,
        name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, FixedErr> {
        self.out.push_str(name)?;
        self.out.push_str("(")?;
        Ok(SeqSer {
            ser: self,
            first: true,
            close: ")",
        })
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        _idx: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, FixedErr> {
        self.out.push_str(name)?;
        self.out.push_str("::")?;
        self.out.push_str(variant)?;
        self.out.push_str("(")?;
        Ok(SeqSer {
            ser: self,
            first: true,
            close: ")",
        })
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, FixedErr> {
        self.out.push_str("{")?;
        Ok(SeqSer {
            ser: self,
            first: true,
            close: "}",
        })
    }
    fn serialize_struct(
        self,
        name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, FixedErr> {
        self.out.push_str(name)?;
        self.out.push_str("{")?;
        Ok(SeqSer {
            ser: self,
            first: true,
            close: "}",
        })
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        _idx: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, FixedErr> {
        self.out.push_str(name)?;
        self.out.push_str("::")?;
        self.out.push_str(variant)?;
        self.out.push_str("{")?;
        Ok(SeqSer {
            ser: self,
            first: true,
            close: "}",
        })
    }
    fn collect_str<T: ?Sized + fmt::Display>(self, value: &T) -> Result<(), FixedErr> {
        write!(self.out, "\"{value}\"").map_err(|_| FixedErr("overflow"))
    }
}

struct Tag;
impl Serialize for Tag {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_unit_struct("Tag")
    }
}

struct Wrapper(u16);
impl Serialize for Wrapper {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_newtype_struct("Wrapper", &self.0)
    }
}

struct Pair(i32, bool);
impl Serialize for Pair {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut ts = s.serialize_tuple_struct("Pair", 2)?;
        ts.serialize_field(&self.0)?;
        ts.serialize_field(&self.1)?;
        ts.end()
    }
}

enum Event<'a> {
    Ping,
    Code(u32),
    Range(i16, i16),
    Note { who: &'a str, level: u8 },
}

impl Serialize for Event<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match *self {
            Event::Ping => s.serialize_unit_variant("Event", 0, "Ping"),
            Event::Code(c) => s.serialize_newtype_variant("Event", 1, "Code", &c),
            Event::Range(lo, hi) => {
                let mut tv = s.serialize_tuple_variant("Event", 2, "Range", 2)?;
                tv.serialize_field(&lo)?;
                tv.serialize_field(&hi)?;
                tv.end()
            }
            Event::Note { who, level } => {
                let mut sv = s.serialize_struct_variant("Event", 3, "Note", 2)?;
                sv.serialize_field("who", who)?;
                sv.serialize_field("level", &level)?;
                sv.end()
            }
        }
    }
}

struct Record<'a> {
    tag: Tag,
    wrap: Wrapper,
    pair: Pair,
    flags: [bool; 3],
    opt: Option<u32>,
    event: Event<'a>,
}

impl Serialize for Record<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Record", 6)?;
        st.serialize_field("tag", &self.tag)?;
        st.serialize_field("wrap", &self.wrap)?;
        st.serialize_field("pair", &self.pair)?;
        st.serialize_field("flags", &self.flags)?;
        st.serialize_field("opt", &self.opt)?;
        st.serialize_field("event", &self.event)?;
        st.end()
    }
}

fn emit<T: Serialize + ?Sized>(out: &mut Out, label: &str, value: &T) -> fmt::Result {
    let mut buf = FixedBuf::new();
    let mut ser = TextSer { out: &mut buf };
    match value.serialize(&mut ser) {
        Ok(()) => writeln!(out, "{label}: {}", buf.as_str()),
        Err(err) => writeln!(out, "{label}: ERR({err})"),
    }
}

fn run(out: &mut Out) -> fmt::Result {
    emit(out, "primitives", &(true, -7_i32, 42_u64, 'R', "core"))?;
    emit(out, "options", &(None::<u8>, Some(99_u16)))?;
    emit(out, "slice", &[10_u8, 20, 30][..])?;
    emit(out, "nonzero", &core::num::NonZeroU32::new(77))?;
    let events = [
        Event::Ping,
        Event::Code(204),
        Event::Range(-12, 34),
        Event::Note {
            who: "rustgm",
            level: 3,
        },
    ];
    for (i, event) in events.iter().enumerate() {
        let mut buf = FixedBuf::new();
        let mut ser = TextSer { out: &mut buf };
        let _ = event.serialize(&mut ser);
        writeln!(out, "event[{i}]: {}", buf.as_str())?;
    }
    let rec = Record {
        tag: Tag,
        wrap: Wrapper(512),
        pair: Pair(-9, true),
        flags: [true, false, true],
        opt: Some(7),
        event: Event::Note {
            who: "pa35",
            level: 1,
        },
    };
    emit(out, "record", &rec)?;
    Ok(())
}
