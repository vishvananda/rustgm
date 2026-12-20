use std::rc::Rc;

trait Read {
    fn read(&self) -> u8;
}
struct Number(u8);
impl Read for Number {
    fn read(&self) -> u8 {
        self.0
    }
}

fn take_box(value: Option<Box<dyn Read>>) -> u8 {
    value.unwrap().read()
}

fn take_shared(value: Option<Rc<dyn Read>>) -> u8 {
    value.unwrap().read()
}

fn take_slice(value: Option<Box<[u8]>>) -> u8 {
    value.unwrap()[1]
}

fn main() {
    let boxed = Some(Box::new(Number(37)) as _);
    let shared = Some(Rc::new(Number(42)) as _);
    let slice = Some(Box::new([1u8, 3, 7]) as _);
    let inferred = Some(Box::new([Default::default(), Default::default()]) as _);
    assert_eq!(take_slice(inferred), 0);
    println!(
        "{} {} {}",
        take_box(boxed),
        take_shared(shared),
        take_slice(slice)
    );
    #[cfg(defaulted)]
    {
        let invalid = Some(Box::new([1, 2, 3]) as _);
        take_slice(invalid);
    }
    #[cfg(wrong)]
    {
        let invalid = Some(Box::new(37u8) as _);
        take_box(invalid);
    }
}
