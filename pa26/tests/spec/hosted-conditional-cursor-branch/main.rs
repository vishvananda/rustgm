use std::marker::PhantomData;

struct Cursor<'a, 'src: 'a, E> {
    view: &'a &'src u8,
    marker: PhantomData<E>,
}

impl<'a, 'src: 'a, E> Copy for Cursor<'a, 'src, E> {}

impl<'a, 'src: 'a, E> Clone for Cursor<'a, 'src, E> {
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

fn parse<R: Record>(bytes: &u8) -> u8 {
    let view = Cursor::<R::Err>::new(&bytes);
    if read(view) == 0 {
        return 0;
    }
    read(view) + 5
}

fn main() {
    let n = 5;
    assert_eq!(parse::<Input>(&n), 10);
}
