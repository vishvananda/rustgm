const OUT: &str = introspect::describe! {
    /// line doc "quoted"
    struct S;
    /** block */
    //! inner
    x
};

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}
