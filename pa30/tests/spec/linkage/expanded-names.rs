macro_rules! prefix { () => { concat!("pa30", "_") }; }
macro_rules! prefixed_item {
    { $attr:ident $name:ident { $item:item } } => {
        #[$attr = concat!(prefix!(), stringify!($name))]
        $item
    };
}
macro_rules! prefixed_extern {
    { $( $vis:vis fn $name:ident ( $( $arg:ident : $ty:ty ),* ) -> $ret:ty; )+ } => {
        unsafe extern "C" {
            $( prefixed_item! { link_name $name { $vis safe fn $name ( $( $arg : $ty ),* ) -> $ret; } } )+
        }
    };
}
macro_rules! named {
    ($symbol:literal, $value:expr) => {
        unsafe extern "C" {
            #[link_name = $symbol]
            safe fn by_literal(x: i32) -> i32;
            #[link_name = $value]
            safe fn by_expression(x: f64) -> f64;
        }
    };
}
prefixed_extern! {
    pub(crate) fn add_three(x: i32) -> i32;
    fn add_half(x: f64) -> f64;
}
named!("pa30_add_three", concat!("pa30_", "add", "_half"));
#[unsafe(export_name = concat!(prefix!(), "doubled"))]
extern "C" fn doubled(x: i32) -> i32 { x * 2 }
unsafe extern "C" {
    #[link_name = "pa30_doubled"]
    safe fn doubled_import(x: i32) -> i32;
}
fn check(ok: bool) { if !ok { let _ = fail(0); } }
fn fail(x: u8) -> u8 { 1 / x }
fn main() {
    check(add_three(39) == 42);
    check(add_half(1.0) == 1.5);
    check(by_literal(1) == 4);
    check(by_expression(2.0) == 2.5);
    check(doubled(4) == 8 && doubled_import(5) == 10);
}
