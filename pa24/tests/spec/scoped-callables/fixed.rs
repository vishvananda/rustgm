struct Scope<'scope, 'env: 'scope> {
    // Keep 'scope invariant while tying it to the enclosing borrow.
    marker: &'scope &'env u8,
    line: fn(&'scope u8),
}

fn apply<'env, F, T>(_: &mut &'env u8, f: F) -> T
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

fn execute<'env, T: 'env>(env: &mut &'env u8, f: impl FnOnce() -> T + 'env) -> T {
    apply(env, |scope| run(scope, f))
}

fn main() {
    let x = 42u8;
    let _ = 1 / ((*execute(&mut &x, || &x) == 42) as u8);
}
