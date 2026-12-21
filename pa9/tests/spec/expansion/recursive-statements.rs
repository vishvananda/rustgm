#![recursion_limit = "256"]

macro_rules! count {
    ($n:ident;) => {};
    ($n:ident; $first:tt $($rest:tt)*) => {
        $n += 1;
        count!(@next $n; $($rest)*);
    };
    (@next $n:ident; $($rest:tt)*) => {
        count!(@step $n; $($rest)*);
    };
    (@step $n:ident; $($rest:tt)*) => {
        count!($n; $($rest)*);
    };
}

fn main() {
    let mut n = 0u32;
    count!(n;
        a b c d e f g h i j k l m n o p
        a b c d e f g h i j k l m n o p
        a b c d e f g h i j k l m n o p
    );
    let _ = 1 / ((n == 48) as u32);
}
