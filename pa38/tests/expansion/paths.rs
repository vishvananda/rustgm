const OUT: &str = introspect::describe!(x::y::<T>(1, -2.5e3f32) f(x) let (a) fn(u8) Self() pub(crate) m!());

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}
