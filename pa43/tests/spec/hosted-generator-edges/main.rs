#![feature(gen_blocks)]

use std::panic::{AssertUnwindSafe, catch_unwind, panic_any, set_hook};

struct Payload {
    field: u8,
}

fn accepts(payload: &Payload, required: u8) -> bool {
    payload.field == required
}

fn check_guard(required: u8, expected: (u8, u8)) {
    let mut stream = gen move {
        let payload = Payload { field: 14 };
        let result = match payload {
            selected if accepts(&selected, required) => {
                yield 17;
                selected.field
            }
            mut fallback => {
                yield 19;
                fallback.field = 22;
                fallback.field
            }
        };
        yield result;
    };
    assert_eq!(stream.next(), Some(expected.0));
    assert_eq!(stream.next(), Some(expected.1));
    assert_eq!(stream.next(), None);
}

fn interrupt(selected: u8, phase: u8) {
    if selected == phase {
        panic_any(phase);
    }
}

fn check_unwind(phase: u8) {
    let mut stream = gen move {
        interrupt(phase, 0);
        yield 71;
        interrupt(phase, 1);
        yield 73;
    };
    if phase == 1 {
        assert_eq!(stream.next(), Some(71));
    }
    let error = catch_unwind(AssertUnwindSafe(|| stream.next())).unwrap_err();
    assert_eq!(error.downcast_ref::<u8>(), Some(&phase));
}

fn main() {
    set_hook(Box::new(|_| {}));
    check_guard(14, (17, 14));
    check_guard(4, (19, 22));
    check_unwind(0);
    check_unwind(1);
    println!("guard decisions and original exceptions survived generator resumption");
}
