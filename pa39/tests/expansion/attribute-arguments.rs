//! An attribute macro's arguments arrive without their delimiters, with
//! each punctuation's jointness; the replaced item is gone.
#[probe::replace(a::b => c, -1, 'x' 'life ..= x.0 #[y] (p [q] {r}) &&= <-)]
fn removed() {}

#[probe::replace()]
struct Empty;

#[cfg(rustc_oracle)]
fn main() {
    println!("{}", REPLACED_REMOVED);
    println!("{}", REPLACED_EMPTY);
}
