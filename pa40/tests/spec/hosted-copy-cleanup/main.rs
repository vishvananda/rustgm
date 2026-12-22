use std::cell::Cell;
use std::hint::black_box;
use std::panic::{catch_unwind, AssertUnwindSafe};

struct Guard<'a>(&'a Cell<u32>);

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn copy_then(src: &[u64], dst: &mut [u64], drops: &Cell<u32>, callback: fn()) {
    let _guard = Guard(drops);
    dst.copy_from_slice(src);
    callback();
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let drops = Cell::new(0);
    let mut dst = [0, 0, 0];
    copy_then(&[], &mut [], &drops, black_box(|| {}));
    assert_eq!(drops.get(), 1);

    let res = catch_unwind(AssertUnwindSafe(|| {
        copy_then(&[4, 5, 6], &mut dst, &drops, black_box(|| panic!("after copy")));
    }));
    assert!(res.is_err());
    assert_eq!(dst, [4, 5, 6]);
    assert_eq!(drops.get(), 2);

    let res = catch_unwind(AssertUnwindSafe(|| {
        copy_then(&[1, 2], &mut dst, &drops, || {});
    }));
    assert!(res.is_err());
    assert_eq!(dst, [4, 5, 6]);
    assert_eq!(drops.get(), 3);
    println!("copy cleanup ok");
}
