use base::{Block, Generator};

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct Counter(u32);

impl Generator for Counter {
    type Output = u32;
    fn generate(&mut self, output: &mut u32) {
        self.0 += 1;
        *output = self.0;
    }
}

fn wrapped(block: &mut Block<Counter>) -> Option<u32> {
    Some(block.next())
}

fn main() {
    let mut block = Block::new(Counter(6), 0);
    let first = wrapped(&mut block);
    let second = block.next();
    check(first == Some(7u32) && second == 8);
}
