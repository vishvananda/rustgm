#[repr(C)]
#[derive(Clone, Copy)]
pub union Mixed {
    integer: u64,
    real: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FloatPair {
    first: f32,
    second: f32,
}

#[repr(C)]
pub union Floating {
    real: f64,
    pair: FloatPair,
}

#[repr(C)]
pub struct Wrapped {
    mixed: Mixed,
    tail: f64,
}

#[repr(C)]
pub union Wide {
    words: [u64; 3],
    mixed: Mixed,
}

unsafe extern "C" {
    safe fn host_mixed(value: Mixed, delta: u64) -> Mixed;
    safe fn host_floating(value: Floating) -> Floating;
    safe fn host_wrapped(value: Wrapped) -> Wrapped;
    safe fn host_wide(value: Wide) -> Wide;
    safe fn check_union_exports();
    safe fn print_union_imports(mixed: u64, floating: f64, head: u64, tail: f64, wide: u64);
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_mixed(value: Mixed, delta: u64) -> Mixed {
    Mixed { integer: unsafe { value.integer } + delta }
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_floating(value: Floating) -> Floating {
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_wrapped(mut value: Wrapped) -> Wrapped {
    value.mixed.integer = unsafe { value.mixed.integer } + 6;
    value.tail += 3.0;
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_wide(value: Wide) -> Wide {
    value
}

fn main() {
    let mixed = host_mixed(Mixed { integer: 100 }, 8);
    let floating = host_floating(Floating { real: 3.5 });
    let wrapped = host_wrapped(Wrapped { mixed: Mixed { integer: 200 }, tail: 2.5 });
    let wide = host_wide(Wide { words: [1, 2, 300] });
    unsafe {
        print_union_imports(
            mixed.integer,
            floating.real,
            wrapped.mixed.integer,
            wrapped.tail,
            wide.words[2],
        );
    }
    check_union_exports();
}
