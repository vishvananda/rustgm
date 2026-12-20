struct Scope<'scope, 'env: 'scope> {
    // Keep 'scope invariant while tying it to the enclosing borrow.
    marker: &'scope &'env u8,
    line: fn(&'scope u8),
}

fn apply<'env, F, T>(f: F) -> T
where
    F: for<'scope> FnOnce(&'scope Scope<'scope, 'env>) -> T,
{
    fn ignore(_: &u8) {}
    f(&Scope {
        marker: &&5,
        line: ignore,
    })
}

fn run<'scope, 'env, F, T>(_: &'scope Scope<'scope, 'env>, f: F) -> T
where
    F: FnOnce() -> T + 'scope,
    T: 'scope,
{
    f()
}

struct Task(u8);

fn handle(mut f: impl FnMut(Task) -> u8) -> u8 {
    f(Task(3)) + f(Task(7))
}

fn execute<W: Fn(Task) -> u8>(wrapper: W) -> u8 {
    let mut pair = (wrapper, 1u8);
    apply(|scope| {
        handle(|task| {
            let _exclusive = &mut pair;
            run(scope, || (pair.0)(task))
        })
    })
}

fn main() {
    let base = 2u8;
    let result = execute(|task| task.0 + base);
    let _ = 1 / ((result == 14) as u8);
}
