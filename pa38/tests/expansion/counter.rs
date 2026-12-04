const OUT: &str = concat!(
    isolation::counter!(),
    " ",
    isolation::counter!(),
    " ",
    isolation::counter!()
);

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}
