fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct W(u32, u32);
impl core::ops::Index<bool> for W {
    type Output = u32;
    fn index(&self, _i: bool) -> &u32 {
        check(false);
        &self.0
    }
}
impl core::ops::IndexMut<bool> for W {
    fn index_mut(&mut self, _i: bool) -> &mut u32 {
        self.1 += 1;
        &mut self.0
    }
}
fn index(seq: &mut u32) -> bool {
    *seq = *seq * 10 + 2;
    false
}
fn rhs(seq: &mut u32) -> u32 {
    *seq = *seq * 10 + 1;
    7
}
fn main() {
    let mut seq = 0;
    let mut w = W(1, 0);
    {
        let mut f = || {
            w[index(&mut seq)] += rhs(&mut seq);
        };
        f();
        f();
    }
    check(seq == 1212 && w.1 == 2);
    check(w.0 == 15);
}
