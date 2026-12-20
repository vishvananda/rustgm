struct Job<F, R>
where
    F: FnOnce(bool) -> R,
{
    work: F,
    result: Option<R>,
}

impl<F, R> Job<F, R>
where
    F: FnOnce(bool) -> R,
{
    fn address(ptr: *const ()) -> *const () {
        #[cfg(not(wrong_result))]
        let job = ptr as *const Self;
        #[cfg(wrong_result)]
        let job = ptr as *const Job<F, u8>;
        job as *const ()
    }
}

fn run<F, R>(job: Job<F, R>) -> R
where
    F: FnOnce(bool) -> R,
{
    let ptr = &job as *const _ as *const ();
    assert_eq!(Job::<F, R>::address(ptr), ptr);
    job.result.unwrap_or_else(|| (job.work)(true))
}

fn main() {
    assert_eq!(
        run(Job {
            work: |ok| if ok { 42u32 } else { 0 },
            result: None
        }),
        42
    );
}
