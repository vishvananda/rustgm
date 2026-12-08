struct Body {
    output: u32,
}

struct Operand {
    input: Option<u32>,
}

impl Operand {
    fn register_types(&self, body: &Body) -> impl Iterator<Item = u32> {
        let input = self.input;
        let output = Some(body.output).filter(|&value| Some(value) != input);
        [input, output].into_iter().flatten()
    }
}

fn visit(body: &Body, operands: &[Operand]) -> u32 {
    let mut trace = 0;
    for ty in operands
        .iter()
        .flat_map(|operand| operand.register_types(body))
    {
        trace = trace * 10 + ty;
    }
    trace
}

fn main() {
    let operands = [
        Operand { input: Some(2) },
        Operand { input: None },
        Operand { input: Some(7) },
    ];
    println!(
        "{} {}",
        visit(&Body { output: 7 }, &operands),
        visit(&Body { output: 5 }, &operands)
    );
}
