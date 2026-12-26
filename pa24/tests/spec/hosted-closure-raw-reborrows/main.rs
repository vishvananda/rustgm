fn call_mut_twice<F: FnMut() -> usize>(mut f: F) -> usize {
    f() + f()
}

fn call_fn<F: Fn() -> usize>(f: &F) -> usize {
    f()
}

fn add<const K: u64>(x: u64) -> u64 { x + K }
fn id<T>(x: T) -> T { x }

#[cfg(conflicting_write)]
fn bad_conflict() {
    let mut x = 1u8;
    let r = &mut x;
    let c = || -> *const u8 { r as *const u8 };
    *r = 2;
    let _ = c();
}

#[cfg(fn_sig_mismatch)]
fn bad_fn_join() {
    fn f1(x: u32) -> u32 { x }
    fn f2(x: u64) -> u64 { x }
    let _ = [f1, f2];
}

fn main() {
    let mut val = 10u8;
    let r = &mut val;
    let mut c = || -> usize {
        let p = r as *mut u8;
        unsafe { *p += 1; *p as usize }
    };
    let s = call_mut_twice(&mut c);
    *r += 1;

    let mut g_val = 5u8;
    let gr = &mut g_val;
    let mut gc = || -> usize {
        let p1 = ((gr)) as *mut u8;
        let p2: *mut u8 = ((gr));
        unsafe { *p1 += 2; *p2 as usize }
    };
    let gs = call_mut_twice(&mut gc);

    let shared = 7u8;
    let sr = &shared;
    let fc = || -> usize {
        let p = sr as *const u8;
        unsafe { *p as usize }
    };
    let fs = call_fn(&fc);

    let same = [add::<4>, add::<4>];
    let diff = [add::<4>, add::<5>];
    let three = [add::<4>, add::<4>, add::<7>];
    let f: fn(u64) -> u64 = if true { add::<1> } else { add::<2> };
    let pair = [id::<u64>, add::<3>];
    let sum = same[0](1) + diff[1](2) + three[2](3) + f(4) + pair[0](5) + pair[1](6);

    println!("{} {} {} {} {}", s, *r, gs, fs, sum);
}
