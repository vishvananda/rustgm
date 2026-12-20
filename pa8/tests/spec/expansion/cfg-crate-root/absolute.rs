macro_rules! emit {
    () => {
        #[cfg_attr(any(), ::$crate::unused)]
        fn answer() -> u8 { 42 }
    };
}
emit!();
fn main(){ let _ = answer(); }
