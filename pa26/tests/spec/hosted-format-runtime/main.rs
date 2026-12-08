use std::fmt::{self, Write};

struct Label<'a>(&'a str);

impl fmt::Display for Label<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.pad(self.0)
    }
}

#[derive(Debug)]
struct Pair<T> {
    left: T,
    right: u8,
}

fn main() -> fmt::Result {
    let mut output = String::new();
    let width = 7;
    let pair = Pair {
        left: 17i32,
        right: 2,
    };
    write!(
        &mut output,
        "{:*>width$.3}|{:+05}|{:04x}|{:?}",
        Label("kettle"),
        -12,
        42,
        pair,
    )?;
    println!("{output}");
    Ok(())
}
