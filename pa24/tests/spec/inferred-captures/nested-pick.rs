struct Choices(u8);

impl Choices {
    fn pick<'a>(&'a self, item: &'a u8) -> &'a u8 {
        if *item == 0 { &self.0 } else { item }
    }
}

fn select(choices: &Choices, item: &u8) -> u8 {
    let nested = |entry| choices.pick(choices.pick(entry));
    *nested(item)
}

fn main() {
    let result = select(&Choices(2), &0) + select(&Choices(3), &7);
    let _ = 1 / ((result == 9) as u8);
}
