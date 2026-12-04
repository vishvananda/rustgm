//! A `macro_rules!` fragment reaches an attribute macro as an invisible
//! group, in the item and in the arguments alike.
macro_rules! invisible {
    ($e:expr, $t:ty, $label:ident) => {
        #[probe::stamp($label)]
        const GROUPED: $t = $e * 2;
        #[probe::replace($e, $t)]
        fn argument() {}
    };
}
invisible!(1 + 2, u32, group);

#[cfg(rustc_oracle)]
fn main() {
    println!("{}", STAMP_GROUP);
    println!("{}", REPLACED_ARGUMENT);
    let _ = GROUPED;
}
