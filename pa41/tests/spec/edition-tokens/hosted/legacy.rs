#![allow(array_into_iter)]

pub struct Item(pub u8);

#[macro_export]
macro_rules! legacy_iter {
    ($values:expr) => { $values.into_iter() };
}

pub fn run() -> u8 {
    let values = [Item(2), Item(3)];
    let mut count = 0;
    for item in values.into_iter() {
        let item: &Item = item;
        count += item.0;
    }
    count + values[0].0
}

pub trait Shape {
    fn measure(&self) -> u8;
}

#[macro_export]
macro_rules! shape_reader {
    ($name:ident) => {
        fn $name<'a>(shape: &'a $crate::Shape) -> &'a $crate::Shape { shape }
    };
}

#[macro_export]
macro_rules! select_legacy_expression {
    ($value:expr) => { 11u8 };
    (const $value:expr) => { 18u8 };
}

include!("observers.rs");
