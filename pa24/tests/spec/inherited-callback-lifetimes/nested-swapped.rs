struct Context<'a> {
    target: &'a mut u8,
}

fn apply<'a, 'b>(
    left: &mut Context<'a>,
    right: &mut Context<'b>,
    action: impl FnOnce(&mut Context<'a>, &mut Context<'b>) -> u8,
) -> u8 {
    let invoke = || {
        (|| {
            *right.target += 1;
            action(right, left)
        })()
    };
    invoke()
}

fn main() {}
