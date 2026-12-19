macro_rules! named_item {
    { $attr:ident $symbol:literal { $item:item } } => {
        #[$attr = $symbol]
        $item
    };
}
macro_rules! imports {
    {
        $(
            $( #[$meta:meta] )*
            $vis:vis fn $name:ident ( $( $arg:ident : $ty:ty ),* $(,)? ) $( -> $ret:ty )? = $symbol:literal;
        )+
    } => {
        unsafe extern "C" {
            $(
                named_item! {
                    link_name $symbol
                    { $( #[$meta] )* $vis fn $name ( $( $arg : $ty ),* ) $( -> $ret )?; }
                }
            )+
        }
    };
    { $( #[$meta:meta] )* $vis:vis static $name:ident: $ty:ty = $symbol:literal; } => {
        unsafe extern "C" {
            named_item! { link_name $symbol { $( #[$meta] )* $vis static $name: $ty; } }
        }
    };
}
macro_rules! declare { ($i:item) => { unsafe extern "C" { $i } }; }
imports! {
    fn absolute(value: i32) -> i32 = "abs";
    pub(crate) fn long_absolute(value: i64,) -> i64 = "labs";
}
imports! { static environment: *const *const u8 = "environ"; }
declare!(safe fn labs(value: i64) -> i64;);
fn main() {
    let small = unsafe { absolute(-3) };
    let large = unsafe { long_absolute(-4) } + labs(-5);
    let _ = (small, large, unsafe { environment });
}
