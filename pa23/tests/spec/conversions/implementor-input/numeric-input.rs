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

fn main() {
    verify(total(&[&3, &8]) == 11);
}

fn verify(ok: bool) {
    let _ = 1 / (ok as u8);
}
