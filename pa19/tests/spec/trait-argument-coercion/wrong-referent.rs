// The unique implementation fixes the argument as `&Program`, so a
// `&mut u8` argument mismatches rather than leaving the input open.
struct Program(u8);

struct Item(u8);

trait Convert<Ctx> {
    fn convert(self, context: Ctx) -> u8;
}

impl Convert<&Program> for Item {
    fn convert(self, program: &Program) -> u8 {
        self.0 + program.0
    }
}

fn run(value: &mut u8) -> u8 {
    Item(1).convert(value)
}

fn main() {
    let mut value = 3;
    let _ = run(&mut value);
}
