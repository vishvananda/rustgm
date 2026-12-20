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
            action(left, right)
        })()
    };
    invoke()
}

fn main() {
    let mut a = 7;
    let mut b = 9;
    let result = apply(
        &mut Context { target: &mut a },
        &mut Context { target: &mut b },
        |left, right| {
            *left.target += *right.target;
            *left.target
        },
    );
    let _ = 1 / ((a == 17 && b == 10 && result == 17) as u8);
}
