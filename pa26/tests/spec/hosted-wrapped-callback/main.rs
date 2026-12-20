use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
type Found = Vec<(usize, &'static str, u32)>;
fn done(v: Found, d: &[(usize, u32)]) -> usize {
    v.len() + d.len()
}
fn batch(out: &mut u32, value: u32) -> usize {
    let looked = catch_unwind(AssertUnwindSafe(|| {
        let mut found: Found = Vec::new();
        let mut delayed: Vec<(usize, u32)> = Vec::new();
        found.push((1, "ok", value));
        *out += value;
        delayed.push((1, value));
        (found, delayed)
    }));
    #[cfg(wrong)]
    let (found, delayed): (Vec<u32>, Vec<(usize, u32)>) = match looked {
        Ok(found) => found,
        Err(panic) => resume_unwind(panic),
    };
    #[cfg(not(wrong))]
    let (found, delayed) = match looked {
        Ok(found) => found,
        Err(panic) => resume_unwind(panic),
    };
    if !found.is_empty() {
        done(found, &delayed)
    } else {
        0
    }
}
fn main() {
    let mut n = 0;
    println!("{}", batch(&mut n, 40) as u32 + n);
}
