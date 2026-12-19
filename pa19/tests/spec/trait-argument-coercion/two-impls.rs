// A second implementation leaves the trait argument open, so the argument
// keeps its own type and `Item: Convert<&mut Program>` does not hold.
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

impl Convert<u8> for Item {
    fn convert(self, value: u8) -> u8 {
        self.0 + value
    }
}

fn run(program: &mut Program) -> u8 {
    Item(1).convert(program)
}

fn main() {
    let mut program = Program(10);
    let _ = run(&mut program);
}
