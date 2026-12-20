struct Context<'a> {
    target: &'a mut u8,
}

fn execute<'a>(
    count: &mut u8,
    context: &mut Context<'a>,
    action: impl FnOnce(&mut u8, &mut Context<'a>) -> u8,
) -> u8 {
    let result = (|| {
        let _ = (|| *context.target)();
        let read = |count: &u8, context: &Context| *count + *context.target;
        let before = read(count, context);
        let _ = 1 / ((before == 9) as u8);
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
