// The unique implementation fixes the method's open trait argument before
// the call's argument is checked, so `&mut Program` coerces to the header's
// `&Program`, also inside a tuple, as in wasm-bindgen's
// `item.convert((program, item_opts, &ctx.module))`.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct Program(u8);

struct Attrs(u8);

struct Item(u8);

struct Static(u8);

trait Convert<Ctx> {
    fn convert(self, context: Ctx) -> u8;
}

impl Convert<&Program> for Item {
    fn convert(self, program: &Program) -> u8 {
        self.0 + program.0
    }
}

impl<'a> Convert<(&Program, Attrs, &'a u8)> for Static {
    fn convert(self, (program, attrs, module): (&Program, Attrs, &'a u8)) -> u8 {
        self.0 + program.0 + attrs.0 + *module
    }
}

fn direct(program: &mut Program) -> u8 {
    let converted = Item(1).convert(program);
    program.0 += 1;
    converted + program.0
}

fn tupled(program: &mut Program, module: &u8) -> u8 {
    let converted = Static(1).convert((program, Attrs(2), module));
    program.0 += 1;
    converted + program.0
}

fn main() {
    let mut program = Program(10);
    check(direct(&mut program) == 22);
    check(tupled(&mut program, &5) == 31);
    check(program.0 == 12);
}
