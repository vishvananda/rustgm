macro_rules! declare {
    ($name:ident) => {
        let $name: u32 = "text";
    };
}

fn main() {
    declare!(value);
    println!("{value}");
}
