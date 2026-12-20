struct Context<'a> {
    target: &'a mut u8,
}

fn apply<'a, 'b>(
    left: &mut Context<'a>,
    right: &mut Context<'b>,
    count: &mut u8,
    action: impl FnOnce(&mut Context<'a>, &mut Context<'b>) -> u8,
) -> u8 {
    (|| {
        *count += 1;
        action(right, left)
    })()
}

fn main() {}
