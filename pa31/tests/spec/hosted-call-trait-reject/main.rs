#![feature(fn_traits)]
fn invoke<F: Fn<(u32,), Output = u32>>(f: F) -> u32 {
    let call = <F as Fn<(u32,)>>::call;
    call(&f, (6,))
}
fn main() { assert_eq!(invoke(|n| n + 1), 7); }
