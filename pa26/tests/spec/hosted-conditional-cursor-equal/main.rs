use std::marker::PhantomData;

struct Cursor<'a, 'src: 'a, E> {
    view: &'a &'src u8,
    marker: PhantomData<E>,
}

impl<'a: 'src, 'src: 'a, E> Copy for Cursor<'a, 'src, E> {}

impl<'a: 'src, 'src: 'a, E> Clone for Cursor<'a, 'src, E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'a, 'src: 'a, E> Cursor<'a, 'src, E> {
    fn new(view: &'a &'src u8) -> Self {
        Self {
            view,
            marker: PhantomData,
        }
    }
}

trait Record {
    type Err;
}

struct Input;

impl Record for Input {
    type Err = String;
}

fn read<E>(v: Cursor<'_, '_, E>) -> u8 {
    **v.view
}

fn use_cursor<'a: 'src, 'src: 'a, R: Record>(view: Cursor<'a, 'src, R::Err>) -> u8 {
    read(view) + read(view)
}

fn main() {
    let n = 5;
    assert_eq!(use_cursor::<Input>(Cursor::new(&&n)), 10);
}
