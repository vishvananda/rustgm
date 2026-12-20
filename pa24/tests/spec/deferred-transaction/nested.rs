struct Context<'a> {
    target: &'a mut u8,
}

enum Outcome<T, E> {
    Done(T),
    Error(E),
}

fn transaction<'a, T>(
    count: &mut u8,
    context: &mut Context<'a>,
    action: impl FnOnce(&mut u8, &mut Context<'a>) -> T,
) -> T {
    action(count, context)
}

fn execute<'a>(
    count: &mut u8,
    context: &mut Context<'a>,
    mut action: impl FnMut(&mut u8, &mut Context<'a>, &u8) -> u8,
) -> Outcome<u8, u8> {
    transaction(count, context, |count, context| {
        let result = (|| {
            (|| {
                *count += 1;
                let value = 3u8;
                let amount = transaction(count, context, |count, context| {
                    action(count, context, &value)
                });
                Outcome::Done(amount)
            })()
        })();
        *context.target += 1;
        *count += 1;
        result
    })
}

fn main() {
    let mut x = 7u8;
    let mut out = 2u8;
    let mut context = Context { target: &mut out };
    let value = execute(&mut x, &mut context, |g, c, b| {
        *c.target += *g + *b;
        *c.target
    });
    let ok = match value {
        Outcome::Done(n) => n == 13,
        Outcome::Error(_) => false,
    };
    let _ = 1 / ((x == 9 && ok && out == 14) as u8);
}
