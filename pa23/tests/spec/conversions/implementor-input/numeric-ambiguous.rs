trait Count {
    fn count(&self) -> usize;
}

impl Count for usize {
    fn count(&self) -> usize {
        *self
    }
}

fn total(values: &[&dyn Count]) -> usize {
    values[0].count() + values[1].count()
}

impl Count for u16 {
    fn count(&self) -> usize {
        *self as usize
    }
}

fn main() {
    let _ = total(&[&4, &5usize]);
}
