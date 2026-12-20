macro_rules! emit {
    () => {
        #[cfg_attr(any(), unused::$crate::hidden)]
        fn answer() -> u8 { 42 }
    };
}
emit!();
fn main(){ let _ = answer(); }
