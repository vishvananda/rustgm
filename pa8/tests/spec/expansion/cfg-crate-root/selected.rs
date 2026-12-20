macro_rules! emit {
    () => {
        #[cfg_attr(all(), cfg_attr(any(), $crate::helper::unused))]
        fn answer() -> u8 { 42 }
    };
}
emit!();
fn main(){ let _ = answer(); }
