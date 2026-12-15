// PA13 audit probe (loop 193), `rustgm --emit-patterns`: a field of an
// overloaded index, `(*Index::index(&w, 1)).0`, inherits the dereference's
// potential invalidity, as `(*r).0` and `r[0].0` do, so `R::Err` must be
// covered. Host rustc 1.98.0 rejects this file (E0004 at `w[1].0`) and so
// does the student (`non-exhaustive match; missing { $ = R::Err }`).
// Known difference: obj/reference/rustgm accepts it, and it also treats a
// grouped `(w[0])` as valid while rejecting a bare `w[0]`.
#[derive(Clone, Copy)]
enum Never {}
#[derive(Clone, Copy)]
enum R {
    Ok(u8),
    Err(Never),
}
struct W([(R, u8); 2]);
impl core::ops::Index<usize> for W {
    type Output = (R, u8);
    fn index(&self, i: usize) -> &(R, u8) {
        &self.0[i]
    }
}
fn f(w: W) -> u8 {
    match w[1].0 {
        R::Ok(x) => x,
    }
}
fn main() {
    let _ = f;
}
