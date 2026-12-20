macro_rules! emit {
    () => {
        #[cfg_attr(any(), $crate::helper::unused(flag))]
        fn answer() -> u8 { 42 }
    };
}
emit!();
fn main(){ let _ = answer(); }
