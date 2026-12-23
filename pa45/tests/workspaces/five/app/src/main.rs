use hello_derive::Hello;
use std::collections::HashMap;

trait Hello {
    fn hello() -> String;
}

#[derive(Hello)]
struct Widget;

fn main() {
    let mut counts = HashMap::new();
    counts.insert(hashbrown::owner(), renamed::total());
    println!("{} -> {}", hashbrown::owner(), counts[hashbrown::owner()]);
    println!("leaf {} stamped {} configured {}", renamed::VERSION, renamed::STAMP, renamed::configured());
    println!("{}", Widget::hello());
    println!("crate {} package {}", module_path!(), env!("CARGO_PKG_NAME"));
}
