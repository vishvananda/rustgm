#![feature(fn_traits)]
fn invoke<F: Fn(u32) -> u32>(f: F) -> u32 {
    let call = <F as Fn<(u32,)>>::call;
    call(&f, (6,))
}
fn increment(x: u32) -> u32 { x + 1 }
fn change<F: FnMut(u32) -> u32>(mut f: F) -> u32 {
    let apply = <F as FnMut<(u32,)>>::call_mut;
    apply(&mut f, (2,)) + apply(&mut f, (5,))
}
fn main() {
    let offset = 4;
    assert_eq!(invoke(|x| x + 1), 7);
    assert_eq!(invoke(|x| x + offset), 10);
    assert_eq!(invoke(increment), 7);
    assert_eq!(invoke(increment as fn(u32) -> u32), 7);
    let mut total = 1;
    assert_eq!(change(|x| { total += x; total }), 11);
}
