#![no_std]
#![no_main]

extern crate alloc;

use alloc::alloc::{GlobalAlloc, Layout};
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cell::Cell;
use core::fmt::{self, Write};
use serde_core::de::{self, Deserialize, Deserializer, MapAccess, Visitor};
use serde_core::ser::{Serialize, SerializeStruct, Serializer};
use serde_json::{Value, from_slice, from_str, json, to_string, to_string_pretty, to_vec};

#[link(name = "c")]
unsafe extern "C" {
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn abort() -> !;
    fn malloc(size: usize) -> *mut u8;
    fn free(pointer: *mut u8);
    fn posix_memalign(out: *mut *mut u8, align: usize, size: usize) -> i32;
}

struct Heap {
    blocks: Cell<usize>,
    bytes: Cell<usize>,
}

unsafe impl Sync for Heap {}

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut pointer = core::ptr::null_mut();
        if layout.align() <= 16 {
            pointer = unsafe { malloc(layout.size()) };
        } else if unsafe { posix_memalign(&mut pointer, layout.align(), layout.size()) } != 0 {
            pointer = core::ptr::null_mut();
        }
        if !pointer.is_null() {
            self.blocks.set(self.blocks.get() + 1);
            self.bytes.set(self.bytes.get() + layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        self.blocks.set(self.blocks.get() - 1);
        self.bytes.set(self.bytes.get() - layout.size());
        unsafe { free(pointer) }
    }
}

#[global_allocator]
static HEAP: Heap = Heap {
    blocks: Cell::new(0),
    bytes: Cell::new(0),
};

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
    let mut status = match run(&mut out) {
        Ok(()) => 0,
        Err(fmt::Error) => 1,
    };
    if writeln!(
        out,
        "heap: {} blocks, {} bytes live",
        HEAP.blocks.get(),
        HEAP.bytes.get()
    )
    .is_err()
    {
        status = 1;
    }
    out.flush();
    status
}

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    count: u32,
    tags: Vec<String>,
    enabled: bool,
}

impl Serialize for Entry {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut st = s.serialize_struct("Entry", 4)?;
        st.serialize_field("name", &self.name)?;
        st.serialize_field("count", &self.count)?;
        st.serialize_field("tags", &self.tags)?;
        st.serialize_field("enabled", &self.enabled)?;
        st.end()
    }
}

impl<'de> Deserialize<'de> for Entry {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Vis;
        impl<'de> Visitor<'de> for Vis {
            type Value = Entry;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Entry object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Entry, M::Error> {
                let mut name = None;
                let mut count = None;
                let mut tags = None;
                let mut enabled = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "name" => name = Some(map.next_value()?),
                        "count" => count = Some(map.next_value()?),
                        "tags" => tags = Some(map.next_value()?),
                        "enabled" => enabled = Some(map.next_value()?),
                        other => {
                            return Err(de::Error::unknown_field(
                                other,
                                &["name", "count", "tags", "enabled"],
                            ));
                        }
                    }
                }
                Ok(Entry {
                    name: name.ok_or_else(|| de::Error::missing_field("name"))?,
                    count: count.ok_or_else(|| de::Error::missing_field("count"))?,
                    tags: tags.ok_or_else(|| de::Error::missing_field("tags"))?,
                    enabled: enabled.ok_or_else(|| de::Error::missing_field("enabled"))?,
                })
            }
        }
        d.deserialize_struct("Entry", &["name", "count", "tags", "enabled"], Vis)
    }
}

fn run(out: &mut Out) -> fmt::Result {
    let raw = r#"{"alpha":1,"beta":[true,false,null,"hi"],"nested":{"k":-42}}"#;
    let parsed: Value = from_str(raw).unwrap();
    writeln!(out, "compact: {}", to_string(&parsed).unwrap())?;
    writeln!(out, "pretty:\n{}", to_string_pretty(&parsed).unwrap())?;
    writeln!(
        out,
        "index: {:?} {:?} {:?}",
        parsed["alpha"], parsed["beta"][3], parsed["nested"]["k"]
    )?;

    let mut constructed = json!({
        "service": "rustgm",
        "ports": [80, 443, 8080],
        "active": true,
        "extra": null
    });
    constructed["ports"]
        .as_array_mut()
        .unwrap()
        .push(json!(9000));
    let bytes = to_vec(&constructed).unwrap();
    let reparsed: Value = from_slice(&bytes).unwrap();
    writeln!(out, "constructed_eq: {}", constructed == reparsed)?;
    writeln!(out, "constructed: {}", to_string(&reparsed).unwrap())?;

    let entry = Entry {
        name: "pa35-alloc".to_string(),
        count: 42,
        tags: alloc::vec!["core".to_string(), "alloc".to_string(), "json".to_string()],
        enabled: true,
    };
    let encoded = to_string(&entry).unwrap();
    let decoded: Entry = from_str(&encoded).unwrap();
    writeln!(out, "entry_json: {encoded}")?;
    writeln!(out, "entry_eq: {}", entry == decoded)?;
    Ok(())
}
