struct Choices(u8);

impl Choices {
    fn pick<'a>(&'a self, item: &'a u8) -> &'a u8 {
        if *item == 0 { &self.0 } else { item }
    }
}

fn select(choices: &Choices, item: &u8) -> u8 {
    let nested = |entry: &u8| choices.pick(choices.pick(entry));
    *nested(item)
}

fn main() {
    let _result = select(&Choices(2), &0);
}
