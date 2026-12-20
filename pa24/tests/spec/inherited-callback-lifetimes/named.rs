struct Context<'a> {
    target: &'a mut u8,
}

fn execute<'a, F: FnOnce(&mut u8, &mut Context<'a>) -> u8>(
    count: &mut u8,
    context: &mut Context<'a>,
    action: F,
) -> u8 {
    let result = (|| {
        *count += 1;
        action(count, context)
    })();
    *count += 1;
    result
}

fn main() {
    let mut x = 7u8;
    let mut out = 2u8;
    let mut context = Context { target: &mut out };
    let value = execute(&mut x, &mut context, |g, c| {
        *c.target += *g;
        *c.target
    });
    let _ = 1 / ((x == 9 && value == 10 && out == 10) as u8);
}
