// Each borrowed slice lives beyond its last use. Both closures in the
// first case have to pass the same borrow back to their creator.
enum Maybe<T> {
    Some(T),
    None,
}
use Maybe::{None, Some};
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct List<T> {
    items: [Maybe<T>; 4],
    len: usize,
}
impl<T> List<T> {
    fn new() -> Self {
        List {
            items: [None, None, None, None],
            len: 0,
        }
    }
    fn push(&mut self, value: T) {
        self.items[self.len] = Some(value);
        self.len += 1;
    }
}
fn apply<B, F: FnMut(B, u8) -> B>(init: B, mut f: F) -> B {
    f(init, b' ')
}
fn main() {
    let owned = [b'x', b'y'];
    let outer = [b'z'];
    let view: &[u8] = &owned;
    let longer: &[u8] = &outer;
    let sliced;
    {
        let mut words = List::new();
        let mut add = |c: u8| {
            if c == b' ' {
                let mut inner = || words.push(view);
                inner();
            }
        };
        add(b' ');
        sliced = words;
    }
    check(sliced.len == 1);

    let sliced;
    {
        let mut last = None;
        let mut add = || {
            last = Some(view);
        };
        add();
        sliced = last;
    }
    check(match sliced {
        Some(_) => true,
        None => false,
    });

    let sliced;
    {
        let mut last = None;
        let mut add = |c: u8| {
            if c == b' ' {
                last = Some(view);
            } else {
                last = Some(longer);
            }
        };
        add(b' ');
        sliced = last;
    }
    check(match sliced {
        Some(_) => true,
        None => false,
    });

    let sliced;
    {
        let mut words = List::new();
        let mut add = || {
            words.items[0] = Some(view);
            words.len = 1;
        };
        add();
        sliced = words;
    }
    check(sliced.len == 1);

    let sliced;
    {
        sliced = apply(List::new(), |mut words, c| {
            if c == b' ' {
                words.push(&*view);
            }
            words
        });
    }
    check(sliced.len == 1);

    let sliced;
    {
        sliced = apply(List::new(), |mut words, c| {
            if c == b' ' {
                words.push(Some(view));
            }
            words
        });
    }
    check(sliced.len == 1);

    let sliced;
    {
        sliced = apply(None, |mut last, c| {
            if c == b' ' {
                last = Some(view);
            }
            last
        });
    }
    check(match sliced {
        Some(_) => true,
        None => false,
    });
}
