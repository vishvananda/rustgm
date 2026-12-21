struct Guard<'a>(&'a mut u32, u32);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        *self.0 += self.1;
    }
}

enum Maybe<'a> {
    Nothing,
    Item(Guard<'a>),
}

enum Event<'a> {
    Empty,
    Scalar(u32),
    One(Guard<'a>),
    Two(Guard<'a>, Guard<'a>),
    Tagged { flag: bool, item: Guard<'a> },
    Pair { left: Guard<'a>, right: u32 },
    Choice(bool, Guard<'a>),
    Nested(Maybe<'a>),
}

fn is_tagged(event: &Event<'_>) -> bool {
    match event {
        Event::Tagged { flag: true, .. } => true,
        _ => false,
    }
}

fn inspect_then_consume(event: Event<'_>, sink: &mut u32) {
    if is_tagged(&event) {
        *sink += 100;
    }
    match event {
        Event::Empty => {}
        Event::Scalar(v) => *sink += v,
        Event::One(g) => {
            *sink += g.1;
        }
        Event::Two(a, _b) => {
            *sink += a.1;
        }
        Event::Tagged { flag, item } => {
            if flag {
                *sink += item.1;
            }
        }
        Event::Pair { left, right } => {
            *sink += left.1 + right;
        }
        Event::Choice(true, g) => {
            *sink += g.1;
        }
        Event::Choice(false, _g) => {
            *sink += 1;
        }
        Event::Nested(Maybe::Item(g)) => {
            *sink += g.1;
        }
        Event::Nested(Maybe::Nothing) => {}
    }
}

fn replace_variant<'a>(slot: &mut Event<'a>, replacement: Event<'a>) {
    *slot = replacement;
}

fn mutate_after_test<'a>(mut event: Event<'a>, replacement: Event<'a>) {
    if let Event::One(_) = event {
        replace_variant(&mut event, replacement);
    }
}

fn main() {
    let mut a = 0;
    let mut b = 0;
    let mut c = 0;
    let mut d = 0;
    let mut e = 0;
    let mut f = 0;
    let mut g = 0;
    let mut sink = 0;

    inspect_then_consume(Event::Empty, &mut sink);
    inspect_then_consume(Event::Scalar(5), &mut sink);
    inspect_then_consume(Event::One(Guard(&mut a, 1)), &mut sink);
    inspect_then_consume(Event::Two(Guard(&mut b, 2), Guard(&mut c, 4)), &mut sink);
    inspect_then_consume(
        Event::Tagged {
            flag: true,
            item: Guard(&mut d, 8),
        },
        &mut sink,
    );
    inspect_then_consume(
        Event::Pair {
            left: Guard(&mut e, 16),
            right: 3,
        },
        &mut sink,
    );
    inspect_then_consume(Event::Choice(false, Guard(&mut f, 32)), &mut sink);
    inspect_then_consume(Event::Nested(Maybe::Nothing), &mut sink);
    inspect_then_consume(Event::Nested(Maybe::Item(Guard(&mut g, 64))), &mut sink);
    let _ = 1 / ((a == 1
        && b == 2
        && c == 4
        && d == 8
        && e == 16
        && f == 32
        && g == 64
        && sink == 5 + 1 + 2 + 100 + 8 + 16 + 3 + 1 + 64) as u8);

    // A mutable borrow can swap the active variant after a discriminant test;
    // the newly installed variant must still drop when the binding leaves scope.
    let mut m0 = 0;
    let mut m1 = 0;
    let mut m2 = 0;
    mutate_after_test(
        Event::One(Guard(&mut m0, 10)),
        Event::Two(Guard(&mut m1, 20), Guard(&mut m2, 40)),
    );
    let _ = 1 / ((m0 == 10 && m1 == 20 && m2 == 40) as u8);

    let mut m3 = 0;
    mutate_after_test(Event::Scalar(0), Event::One(Guard(&mut m3, 100)));
    let _ = 1 / ((m3 == 100) as u8);
}
