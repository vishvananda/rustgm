const OUT: &str = course::describe2!(a + b, [c] { d } (e) 1.5 "s" 'x');

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}
