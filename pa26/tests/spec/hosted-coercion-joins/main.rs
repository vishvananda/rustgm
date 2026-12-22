use std::borrow::Cow;
use std::fmt::Debug;

trait Build<T> {
    fn build(value: T) -> Self;
}

struct View<'a, T: ?Sized>(&'a T);

impl<'a, T: ?Sized> Build<&'a T> for View<'a, T> {
    fn build(value: &'a T) -> Self {
        View(value)
    }
}

fn view<'a, T: Debug + 'a>(item: &'a T) -> View<'a, dyn Debug + 'a> {
    View::build(item)
}

fn size(v: &Vec<u8>, short: bool) -> usize {
    let a = loop {
        if short {
            break &v[..1];
        }
        break v;
    };
    let b = 'pick: {
        if short {
            break 'pick &v[..1];
        }
        v
    };
    a.len() + b.len()
}

fn main() {
    let v = vec![4u8, 5, 6];
    assert_eq!((size(&v, true), size(&v, false)), (2, 6));
    let values = [Box::new(7u16), Box::new(8u8) as Box<dyn Debug>];
    let text = String::from("first");
    let borrowed = |s| s as &str;
    let cast = |n| n as &dyn Debug;
    let to_box = |n| n as Box<dyn Debug>;
    let mut pairs = vec![(Cow::Borrowed("key"), 1u32)];
    let slice = &mut pairs as &mut [(Cow<str>, u32)];
    slice[0].1 = 2;
    println!("{:?} {:?} {}", values, pairs, borrowed(&text));
    println!("{:?} {:?} {:?}", cast(&v), to_box(Box::new(9u8)), view(&v).0);
}
