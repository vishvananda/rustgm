use base::{Blocks, Generator};

struct Counter(u32);

impl Generator for Counter {
    type Output = [u32; 2];
    fn generate(&mut self, output: &mut [u32; 2]) {
        self.0 += 2;
        output[0] = self.0;
        output[1] = self.0 + 1;
    }
}

fn main() {
    let mut blocks = Blocks::new(Counter(4), 0);
    let _word: u16 = blocks.next_word();
}
