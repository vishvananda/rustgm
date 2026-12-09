pub fn main() {
    let mut total = 0u32;
    let mut add = async |increment: u32| {
        total += increment;
    };
    let first = add(1);
    let second = add(2);
    // The first future still owns the exclusive borrow of the closure.
    drop(first);
    drop(second);
}
