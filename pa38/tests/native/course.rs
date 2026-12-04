//! Macros over the original proc-macro2 and quote, in a native program.
course::constants!(alpha = 1, beta = 20, gamma = 300);
course::greeter!(welcome);

fn main() {
    println!("{}", ALPHA + BETA + GAMMA);
    println!("{}", welcome());
    let copies = course::repeat!(3, "ab".len() * 2);
    println!("{copies:?}");
    print!("{}", course::describe2!(x::y(1, -2) { z } [w] 'q' b"by"));
}
