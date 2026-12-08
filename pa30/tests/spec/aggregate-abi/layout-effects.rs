#[repr(C)]
struct Empty;

struct RustFields {
    byte: u8,
    word: u64,
}

#[repr(C)]
struct Mixed {
    fields: RustFields,
    real: f64,
}

unsafe extern "C" {
    safe fn record(tag: u32, byte: u8, word: u64, real: f64);
}

extern "C" fn make_empty() -> Empty {
    record(11, 0, 0, 0.0);
    Empty
}

extern "C" fn call(_empty: Empty, tag: u32, item: Mixed) -> Empty {
    record(tag, item.fields.byte, item.fields.word, item.real);
    Empty
}

fn main() {
    let callee: extern "C" fn(Empty, u32, Mixed) -> Empty = call;
    let _: Empty = callee(
        make_empty(),
        12,
        Mixed {
            fields: RustFields {
                byte: 7,
                word: 8589934603,
            },
            real: 4.25,
        },
    );
}
