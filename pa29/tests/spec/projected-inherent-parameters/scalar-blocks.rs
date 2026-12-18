use base::{Blocks, Generator};

struct Counter(u32);

impl Generator for Counter {
    type Output = u32;
    fn generate(&mut self, output: &mut u32) {
        self.0 += 1;
        *output = self.0;
    }
}

fn main() {
    let mut blocks = Blocks::raw(Counter(4), 0);
    let _ = blocks.next_word();
}
