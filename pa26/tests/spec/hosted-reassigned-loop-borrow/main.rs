#[derive(Clone)]
struct Model {
    slots: Vec<usize>,
}
impl Model {
    fn get(&self, k: usize) -> &usize {
        &self.slots[k]
    }
    fn last(&self) -> &usize {
        self.slots.last().unwrap()
    }
    fn sum(&self) -> usize {
        let mut total = 0;
        for mut next in &self.slots {
            if *next == 3 {
                continue;
            }
            let mut row = self.clone();
            if *row.get(*next) == 2 {
                row.slots.push(1);
                next = row.last();
                #[cfg(overwrite)]
                row.slots.push(0);
            }
            total += *row.get(*next);
        }
        total
    }
}
fn main() {
    println!(
        "{}",
        Model {
            slots: vec![2, 3, 0, 1]
        }
        .sum()
    );
}
