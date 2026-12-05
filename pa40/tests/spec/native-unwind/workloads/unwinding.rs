use std::{
    cell::Cell,
    hint::black_box,
    panic::{self, AssertUnwindSafe, catch_unwind, set_hook},
};

struct Field;
impl Drop for Field {
    fn drop(&mut self) {
        println!("field");
    }
}

struct Parent {
    id: u8,
    _field: Field,
}
impl Drop for Parent {
    fn drop(&mut self) {
        println!("parent {}", self.id);
        if self.id == 1 {
            panic!("from drop");
        }
    }
}

struct Outer;
impl Drop for Outer {
    fn drop(&mut self) {
        println!("outer");
    }
}

struct Returned;
impl Drop for Returned {
    fn drop(&mut self) {
        println!("result");
    }
}

fn returning() -> Returned {
    let _parent = Parent {
        id: 1,
        _field: Field,
    };
    Returned
}

fn interrupted_binding() {
    let _result = {
        let _parent = Parent {
            id: 1,
            _field: Field,
        };
        Returned
    };
}

fn interrupted_break() -> Returned {
    loop {
        let _parent = Parent {
            id: 1,
            _field: Field,
        };
        break Returned;
    }
}

fn array() {
    let _parents = [
        Parent {
            id: 1,
            _field: Field,
        },
        Parent {
            id: 2,
            _field: Field,
        },
    ];
}

struct Mark<'a>(&'a Cell<u32>, u32);
impl Drop for Mark<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() * 10 + self.1);
    }
}

fn payload_and_guards() {
    let trace = Cell::new(0);
    let payload = panic::catch_unwind(AssertUnwindSafe(|| {
        let _first = Mark(&trace, 1);
        let _second = Mark(&trace, 2);
        panic::panic_any(43u32);
    }))
    .unwrap_err();
    assert_eq!(payload.downcast_ref::<u32>(), Some(&43));
    assert_eq!(trace.get(), 21);

    let bounds = panic::catch_unwind(AssertUnwindSafe(|| {
        let _third = Mark(&trace, 3);
        black_box([11, 12][black_box(2)]);
    }));
    assert!(bounds.is_err());
    assert_eq!(trace.get(), 213);

    let overflow = panic::catch_unwind(AssertUnwindSafe(|| {
        let _fourth = Mark(&trace, 4);
        black_box(black_box(255u8) + 1);
    }));
    assert!(overflow.is_err());
    assert_eq!(trace.get(), 2134);
    println!("payload 43, cleanup {}", trace.get());
}

fn main() {
    set_hook(Box::new(|_| {}));
    let mode = std::env::args().nth(1).unwrap();
    if mode == "payload-and-guards" {
        payload_and_guards();
    } else if mode == "assign" {
        let mut item = Parent {
            id: 1,
            _field: Field,
        };
        let stopped = catch_unwind(AssertUnwindSafe(|| {
            item = Parent {
                id: 2,
                _field: Field,
            };
        }));
        println!("stopped {} current {}", stopped.is_err(), item.id);
    } else if mode == "return" {
        let stopped = catch_unwind(returning);
        println!("stopped {}", stopped.is_err());
    } else if mode == "binding" {
        let stopped = catch_unwind(interrupted_binding);
        println!("stopped {}", stopped.is_err());
    } else if mode == "break" {
        let stopped = catch_unwind(interrupted_break);
        println!("stopped {}", stopped.is_err());
    } else if mode == "array" {
        let stopped = catch_unwind(array);
        println!("stopped {}", stopped.is_err());
    } else {
        let stopped = catch_unwind(|| {
            let _outer = Outer;
            let _parent = Parent {
                id: 1,
                _field: Field,
            };
            if mode == "double" {
                panic!("original");
            }
        });
        println!("stopped {}", stopped.is_err());
    }
}
