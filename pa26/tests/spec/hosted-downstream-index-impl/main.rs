struct Slot(usize);

impl<T> core::ops::Index<Slot> for [T] {
    type Output = T;
    fn index(&self, idx: Slot) -> &T {
        &self[idx.0]
    }
}

struct Other;

#[cfg(wrong_index)]
fn bad(xs: &[u32]) -> u32 {
    xs[Other]
}

fn read_generic<T: Copy>(xs: &[T], idx: Slot) -> T {
    xs[idx]
}

fn main() {
    let data = [10u32, 20, 30];
    println!("{} {}", data.as_slice()[Slot(1)], read_generic(&data, Slot(2)));
}
