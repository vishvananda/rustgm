use std::sync::atomic::{
    AtomicBool, AtomicI8, AtomicI16, AtomicI32, AtomicI64, AtomicIsize, AtomicPtr, AtomicU8,
    AtomicU16, AtomicU32, AtomicU64, AtomicUsize,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};

macro_rules! integer_accessors {
    ($atomic:ty, $scalar:ty) => {{
        let mut value = 11 as $scalar;
        let borrowed = <$atomic>::from_mut(&mut value);
        assert_eq!(
            borrowed.try_update(AcqRel, Acquire, |old| Some(old + 3)),
            Ok(11)
        );
        assert_eq!(borrowed.try_update(AcqRel, Acquire, |_| None), Err(14));
        assert_eq!(borrowed.update(AcqRel, Relaxed, |old| old + 5), 14);
        let same_value = unsafe { <$atomic>::from_ptr(borrowed.as_ptr()) };
        assert_eq!(same_value.swap(23, Release), 19);
        assert_eq!(value, 23);

        let mut values: [$scalar; 4] = [3, 5, 7, 11];
        let middle = <$atomic>::from_mut_slice(&mut values[1..3]);
        assert_eq!(middle.len(), 2);
        middle[1].store(13, Release);
        let scalars = <$atomic>::get_mut_slice(middle);
        assert_eq!(scalars, [5, 13]);
        scalars[0] = 17;
        assert_eq!(values, [3, 17, 13, 11]);

        let mut owned = <$atomic>::new(29);
        *owned.get_mut() = 31;
        assert_eq!(owned.into_inner(), 31);
        let empty = <$atomic>::from_mut_slice(&mut values[4..]);
        assert!(<$atomic>::get_mut_slice(empty).is_empty());
    }};
}

fn bool_accessors() {
    let mut value = false;
    let borrowed = AtomicBool::from_mut(&mut value);
    assert_eq!(
        borrowed.try_update(AcqRel, Acquire, |old| Some(!old)),
        Ok(false)
    );
    assert_eq!(borrowed.try_update(AcqRel, Acquire, |_| None), Err(true));
    assert!(borrowed.update(AcqRel, Relaxed, |old| !old));
    let same_value = unsafe { AtomicBool::from_ptr(borrowed.as_ptr()) };
    assert!(!same_value.swap(true, Release));
    assert!(value);

    let mut flags = [true, false, true, true];
    let middle = AtomicBool::from_mut_slice(&mut flags[1..3]);
    assert_eq!(middle.len(), 2);
    middle[1].store(false, Release);
    let scalars = AtomicBool::get_mut_slice(middle);
    assert_eq!(scalars, [false, false]);
    scalars[0] = true;
    assert_eq!(flags, [true, true, false, true]);

    let mut owned = AtomicBool::new(false);
    *owned.get_mut() = true;
    assert!(owned.into_inner());
}

fn pointer_accessors() {
    let mut data = [3, 5, 7, 11, 13];
    let first = data.as_mut_ptr();
    let second = unsafe { first.add(1) };
    let third = unsafe { first.add(2) };
    let mut value = first;
    let borrowed = AtomicPtr::from_mut(&mut value);
    assert_eq!(
        borrowed.try_update(AcqRel, Acquire, |_| Some(second)),
        Ok(first)
    );
    assert_eq!(borrowed.try_update(AcqRel, Acquire, |_| None), Err(second));
    assert_eq!(borrowed.update(AcqRel, Relaxed, |_| third), second);
    let same_value = unsafe { AtomicPtr::from_ptr(borrowed.as_ptr()) };
    assert_eq!(same_value.swap(first, Release), third);
    assert_eq!(value, first);

    let mut pointers = [first, second, third, first];
    let middle = AtomicPtr::from_mut_slice(&mut pointers[1..3]);
    assert_eq!(middle.len(), 2);
    middle[1].store(second, Release);
    let scalars = AtomicPtr::get_mut_slice(middle);
    assert_eq!(scalars, [second, second]);
    scalars[0] = third;
    assert_eq!(pointers, [first, third, second, first]);

    let mut owned = AtomicPtr::new(first);
    *owned.get_mut() = third;
    assert_eq!(owned.into_inner(), third);
}

fn main() {
    integer_accessors!(AtomicI8, i8);
    integer_accessors!(AtomicI16, i16);
    integer_accessors!(AtomicI32, i32);
    integer_accessors!(AtomicI64, i64);
    integer_accessors!(AtomicIsize, isize);
    integer_accessors!(AtomicU8, u8);
    integer_accessors!(AtomicU16, u16);
    integer_accessors!(AtomicU32, u32);
    integer_accessors!(AtomicU64, u64);
    integer_accessors!(AtomicUsize, usize);
    bool_accessors();
    pointer_accessors();
    println!("all selected atomic accessors preserved scalar and slice storage");
}
