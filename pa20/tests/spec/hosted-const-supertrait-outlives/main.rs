#[cfg(not(no_static_supertrait))]
pub trait Base: Copy + 'static {}

#[cfg(no_static_supertrait)]
pub trait Base: Copy {}

pub struct Map<'a, T: Base>(pub &'a T);

pub trait Sub: Base {
    const SINGLETON: &'static Map<'static, Self>;
}

#[derive(Copy, Clone)]
struct Item(u32);
impl Base for Item {}

static ITEM: Item = Item(77);
static MAP: Map<'static, Item> = Map(&ITEM);

impl Sub for Item {
    const SINGLETON: &'static Map<'static, Self> = &MAP;
}

fn main() {
    println!("{}", Item::SINGLETON.0.0);
}
