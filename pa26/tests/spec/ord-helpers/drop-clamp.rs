fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct K<'a> {
    seen: &'a mut u8,
    key: i32,
    tag: u8,
}
impl<'a> PartialEq for K<'a> {
    fn eq(&self, o: &Self) -> bool {
        self.key == o.key
    }
}
impl<'a> Eq for K<'a> {}
impl<'a> PartialOrd for K<'a> {
    fn partial_cmp(&self, o: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl<'a> Ord for K<'a> {
    fn cmp(&self, o: &Self) -> core::cmp::Ordering {
        self.key.cmp(&o.key)
    }
}
impl<'a> Drop for K<'a> {
    fn drop(&mut self) {
        *self.seen += self.tag;
    }
}
fn main() {
    let mut a = 0;
    let mut b = 0;
    let mut c = 0;
    {
        let result = K {
            key: 2,
            tag: 1,
            seen: &mut a,
        }
        .clamp(
            K {
                key: 2,
                tag: 2,
                seen: &mut b,
            },
            K {
                key: 2,
                tag: 3,
                seen: &mut c,
            },
        );
        check(result.tag == 1);
    }
    check(a == 1 && b == 2 && c == 3);
}
