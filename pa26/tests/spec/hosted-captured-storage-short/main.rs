struct Tag<'a>(&'a u8);

fn keep<'a, F: FnOnce() + 'static>(_func: F, data: &'a u8) -> Tag<'a> {
    Tag(data)
}

fn main() {
    let slot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let copy = slot.clone();
    let value = 42;
    let tag = keep(
        move || {
            drop(copy.borrow_mut().take());
        },
        &value,
    );
    *slot.borrow_mut() = Some(tag);
}
