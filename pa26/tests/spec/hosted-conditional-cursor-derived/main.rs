#[allow(dead_code)]
use std::marker::PhantomData;

#[derive(Copy, Clone)]
struct Cursor<'a, 'src: 'a, E> {
    view: &'a &'src u8,
    marker: PhantomData<E>,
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
    read(view) + read(view)
}

fn main() {
    let n = 5;
    assert_eq!(parse::<Input>(&n), 10);
}
