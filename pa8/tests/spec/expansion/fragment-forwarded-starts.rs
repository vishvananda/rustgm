macro_rules! item { { $item:item } => { $item }; }
macro_rules! forward_function {
    { $vis:vis fn $name:ident () -> $result:ty; } => { item! { $vis fn $name () -> $result { 0 } } };
}
macro_rules! forward_struct { { $vis:vis struct $name:ident; } => { item! { $vis struct $name; } }; }
macro_rules! visible { ($v:vis $t:ty) => { 1 }; }
macro_rules! typed { ($t:ty) => { visible!($t) }; }
macro_rules! statement { ($s:stmt) => { $s }; }
macro_rules! expression { ($e:expr) => { statement!($e) }; }
macro_rules! identity { ($($t:tt)*) => { $($t)* }; }
macro_rules! invoke { ($p:path) => { item!($p! { struct Invoked; }); }; }
forward_function! { fn private() -> u8; }
forward_function! { pub(crate) fn shared() -> u8; }
forward_struct! { struct Plain; }
invoke!(identity);
fn main() {
    let mut count: u8 = typed!(u8);
    expression!(count += private() + shared());
    let _ = (count, Plain, Invoked);
}
