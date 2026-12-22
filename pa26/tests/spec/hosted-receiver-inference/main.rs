use std::ops::Deref;
use std::rc::Rc;

struct View<A, B>(A, B);

impl<A, B> View<A, B> {
    fn visit(&self) {}
}

impl<A, B> Deref for View<A, B> {
    type Target = B;
    fn deref(&self) -> &B { &self.1 }
}

fn main() {
    let shared = Rc::new(Default::default());
    #[cfg(shared_late)]
    let _ = shared.clone();
    #[cfg(not(shared_late))]
    let _ = Rc::clone(&shared);
    let _: Rc<u8> = shared;

    let owned = Box::new(Default::default());
    #[cfg(box_late)]
    let _ = owned.clone();
    let _: Box<u8> = owned;

    let pointer = std::ptr::null();
    #[cfg(pointer_late)]
    let _ = pointer.is_null();
    let _: *const u8 = pointer;

    let nested = std::ptr::null::<*const _>();
    #[cfg(nested_pointer)]
    let _ = nested.is_null();
    let _: *const *const u8 = nested;

    let mut values = Vec::new();
    #[cfg(iter_late)]
    for value in &values {
        let _ = value.clone();
    }
    let _ = values.len();
    values.push(7u8);

    #[cfg(view_late)]
    let view = View(1u8, Default::default());
    #[cfg(not(view_late))]
    let view = View(Default::default(), 7u8);
    view.visit();
    let _: View<u8, u8> = view;

    let outer = Rc::new(View(7u8, Default::default()));
    #[cfg(nested_shared)]
    let _ = outer.clone();
    let _: Rc<View<u8, u8>> = outer;

    let numeric = Rc::new(7);
    let _: Rc<u8> = numeric.clone();
}
