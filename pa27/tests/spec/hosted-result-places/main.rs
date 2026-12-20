#[derive(Debug, PartialEq, Eq)]
#[repr(C)]
struct Wide(u64, u64, u64);
#[inline(never)]
fn triple(x: u64) -> Wide {
    Wide(x, x + 1, x + 2)
}

#[inline(never)]
fn rotate(x: &Wide) -> Wide {
    Wide(x.1, x.2, x.0)
}

#[repr(C, packed)]
struct Packed(u8, Wide);

struct Record {
    a: Wide,
    b: Wide,
}

struct Guard<'a>(&'a std::cell::Cell<u64>, Wide);
impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() * 10 + self.1.1);
    }
}

#[inline(never)]
fn guard(total: &std::cell::Cell<u64>, x: u64) -> Guard<'_> {
    Guard(total, triple(x))
}

fn partial(total: &std::cell::Cell<u64>, x: Option<u64>) -> Option<u64> {
    let triple_field = (guard(total, 1), guard(total, 2), triple(x?));
    Some(triple_field.2.1)
}

fn main() {
    let mut v = triple(50);
    v = rotate(&v);
    assert_eq!(v, Wide(51, 52, 50));
    let pair = (triple(10), triple(20));
    let array = [triple(30), triple(40)];
    let item = Record {
        b: triple(60),
        a: triple(70),
    };
    let packed = Packed(9, triple(80));
    let read = packed.1.1;
    assert_eq!((pair.0.1, pair.1.2), (11, 22));
    assert_eq!((array[0].2, array[1].0), (32, 40));
    assert_eq!((item.a.1, item.b.2), (71, 62));
    assert_eq!((packed.0, read), (9, 81));
    let digits = std::cell::Cell::new(0);
    assert_eq!(partial(&digits, None), None);
    assert_eq!(digits.get(), 32);
    assert_eq!(partial(&digits, Some(7)), Some(8));
    assert_eq!(digits.get(), 3223);
    println!("{}", digits.get());
}
