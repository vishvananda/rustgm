struct Context<'a> {
    target: &'a mut u8,
}

fn transaction<'a, T, E>(
    count: &mut u8,
    context: &mut Context<'a>,
    pending: impl FnOnce() -> T,
    action: impl FnOnce(&mut u8, &mut Context<'a>) -> Result<T, E>,
) -> Result<T, E> {
    if *count == 0 {
        return Ok(pending());
    }
    action(count, context)
}

fn simultaneous<'a, T>(
    count: &mut u8,
    context: &mut Context<'a>,
    action: impl FnOnce(&mut u8, &mut Context<'a>) -> Result<Vec<T>, u8>,
) -> Result<Vec<T>, u8> {
    action(count, context)
}

fn execute<'a>(
    count: &mut u8,
    context: &mut Context<'a>,
    events: Vec<u8>,
    mut action: impl FnMut(&mut u8, &mut Context<'a>, &u8) -> Result<u8, u8>,
) -> Result<u8, u8> {
    transaction(
        count,
        context,
        || 0,
        |count, context| {
            let snapshot = *context.target;
            let result = (|| {
                *count += 1;
                let outcomes = simultaneous(count, context, |count, context| {
                    let mut items = Vec::new();
                    for event in events {
                        *context.target = snapshot;
                        let value = action(count, context, &event)?;
                        items.push(value);
                    }
                    Ok(items)
                })?;
                Ok(outcomes[0])
            })();
            *context.target = snapshot;
            *count += 1;
            result
        },
    )
}

fn main() {
    let mut count = 7;
    let mut out = 2;
    let mut context = Context { target: &mut out };
    let result = execute(&mut count, &mut context, vec![3], |n, cx, value| {
        *cx.target += *n + *value;
        Ok(*cx.target)
    });
    assert_eq!(result, Ok(13));
    assert_eq!(*context.target, 2);
    let failure = execute(&mut count, &mut context, vec![4], |_, cx, value| {
        *cx.target += *value;
        Err(*cx.target)
    });
    assert_eq!(failure, Err(6));
    assert_eq!((count, out), (11, 2));
}
