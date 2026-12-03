// A macro defined through an `item` fragment has two attribute owners: the
// forwarding macro's doc comment and the captured `#[macro_export]`. With
// local macro allowances active, both name one source macro definition.
#![feature(allow_internal_unstable)]

macro_rules! wrap {
    ($m:item) => {
        /// Documented by the forwarding macro.
        $m
    };
}

wrap![
    #[macro_export]
    macro_rules! inner {
        () => {
            7
        };
    }
];

fn main() {
    let value: i32 = inner!();
    let _ = 1 / (value - 6);
}
