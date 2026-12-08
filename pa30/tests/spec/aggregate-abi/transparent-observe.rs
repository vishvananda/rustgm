#[repr(C)]
pub struct Pair {
    value: f64,
    mark: u64,
}

#[repr(transparent)]
pub struct Wrapped(Pair, ());

#[repr(C)]
pub struct Nested {
    item: Wrapped,
}

#[repr(C, packed)]
pub struct Tight {
    mark: u8,
    value: f64,
}

#[repr(transparent)]
pub struct WrappedTight(Tight);

unsafe extern "C" {
    safe fn host_wrapped(value: Wrapped) -> Wrapped;
    safe fn host_nested(value: Nested) -> Nested;
    safe fn host_tight(value: WrappedTight) -> WrappedTight;
    safe fn print_imports(a: f64, b: u64, c: f64, d: u64, e: u8, f: f64);
    safe fn check_exports();
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_wrapped(mut value: Wrapped) -> Wrapped {
    value.0.value += 3.0;
    value.0.mark += 30;
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_nested(mut value: Nested) -> Nested {
    value.item.0.value += 4.0;
    value.item.0.mark += 40;
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rust_tight(value: WrappedTight) -> WrappedTight {
    WrappedTight(Tight {
        mark: value.0.mark + 5,
        value: value.0.value + 5.0,
    })
}

fn main() {
    let a = host_wrapped(Wrapped(
        Pair {
            value: 1.5,
            mark: 10,
        },
        (),
    ));
    let b = host_nested(Nested {
        item: Wrapped(
            Pair {
                value: 2.5,
                mark: 20,
            },
            (),
        ),
    });
    let c = host_tight(WrappedTight(Tight {
        mark: 3,
        value: 3.5,
    }));
    print_imports(
        a.0.value,
        a.0.mark,
        b.item.0.value,
        b.item.0.mark,
        c.0.mark,
        c.0.value,
    );
    check_exports();
}
