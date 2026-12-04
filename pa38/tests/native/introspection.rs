//! Token transport in a native program: descriptions of the invocation's
//! tokens, streams kept whole or rebuilt, and functions built from trees.
macro_rules! forward {
    ($e:expr) => {
        introspect::triple!($e)
    };
}
macro_rules! forward_rebuilt {
    ($e:expr) => {
        introspect::triple_rebuilt!($e)
    };
}

introspect::echo! {
    fn spaced() -> &'static str {
        stringify!(a+b {x} (y)z)
    }
}
introspect::rebuild! {
    fn rebuilt() -> &'static str {
        stringify!(a+b {x} (y)z)
    }
}
introspect::make_function!(seven, 7);

fn main() {
    println!("{}", introspect::describe!(a+b /// doc
        c 'd "e" 1u8));
    println!("{}", introspect::construct!());
    println!("kept {}", forward!(1 + 2));
    println!("rebuilt {}", forward_rebuilt!(1 + 2));
    println!("{} | {}", spaced(), rebuilt());
    println!("seven {}", seven());
}
