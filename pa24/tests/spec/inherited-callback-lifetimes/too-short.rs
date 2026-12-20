struct Context<'a> {
    target: &'a mut u8,
}

fn execute<'a>(
    count: &mut u8,
    context: &mut Context<'a>,
    action: impl FnOnce(&mut u8, &'a mut Context<'a>) -> u8,
) -> u8 {
    let result = (|| {
        *count += 1;
        action(count, context)
    })();
    *count += 1;
    result
}

fn main() {}
