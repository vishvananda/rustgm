// The coerced shared reborrow lives as long as the result that keeps it,
// so the program cannot change while `kept` is in use.
struct Program(u8);

struct Item(u8);

trait Keep<Ctx> {
    fn keep(self, context: Ctx) -> Ctx;
}

impl Keep<&Program> for Item {
    fn keep(self, program: &Program) -> &Program {
        program
    }
}

fn run(program: &mut Program) -> u8 {
    let kept = Item(1).keep(program);
    program.0 += 1;
    kept.0
}

fn main() {
    let mut program = Program(10);
    let _ = run(&mut program);
}
