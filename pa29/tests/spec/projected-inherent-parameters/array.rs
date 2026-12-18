use base::{Blocks, Generator};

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
    type Output = [u32; 2];
    fn generate(&mut self, output: &mut [u32; 2]) {
        self.0 += 2;
        output[0] = self.0;
        output[1] = self.0 + 1;
    }
}

struct Wide(u8);

impl Generator for Wide {
    type Output = [u8; 3];
    fn generate(&mut self, output: &mut [u8; 3]) {
        self.0 += 10;
        *output = [self.0, self.0 + 1, self.0 + 2];
    }
}

struct Rng {
    core: Blocks<Counter>,
}

impl Rng {
    fn next_u32(&mut self) -> Option<u32> {
        Some(self.core.next_word())
    }
}

fn main() {
    let mut rng = Rng { core: Blocks::new(Counter(4), 0) };
    let first = rng.next_u32();
    let second = rng.core.next_word();
    let third = rng.core.next_word();
    check(first == Some(6u32) && second == 7 && third + 1 == 9);
    let mut wide = Blocks::new(Wide(0), 0);
    let low = wide.next_word();
    let middle = wide.next_word();
    let high = wide.next_word();
    let again = wide.next_word();
    check(low == 10 && middle == 11 && high == 12 && again == 20);
}
