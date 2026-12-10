fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

macro_rules! gen_stage {
    ($name:ident, $k:expr) => {
        mod $name {
            pub const K: u32 = $k;
            pub struct Node<T> {
                pub value: T,
                pub weight: u32,
            }
            impl<T: Copy> Node<T> {
                pub fn map<F: Fn(T, u32) -> u32>(&self, f: F) -> u32 {
                    f(self.value, self.weight + K)
                }
            }
            pub fn eval(input: u32) -> u32 {
                let n = Node {
                    value: input,
                    weight: K * 2,
                };
                n.map(|v, w| v + w)
            }
        }
    };
}

gen_stage!(s0, 1);
gen_stage!(s1, 2);
gen_stage!(s2, 3);
gen_stage!(s3, 4);
gen_stage!(s4, 5);
gen_stage!(s5, 6);
gen_stage!(s6, 7);
gen_stage!(s7, 8);
gen_stage!(s8, 9);
gen_stage!(s9, 10);
gen_stage!(s10, 11);
gen_stage!(s11, 12);

fn main() {
    let mut acc = 0u32;
    acc = s0::eval(acc);
    acc = s1::eval(acc);
    acc = s2::eval(acc);
    acc = s3::eval(acc);
    acc = s4::eval(acc);
    acc = s5::eval(acc);
    acc = s6::eval(acc);
    acc = s7::eval(acc);
    acc = s8::eval(acc);
    acc = s9::eval(acc);
    acc = s10::eval(acc);
    acc = s11::eval(acc);
    // Sum of 3 * k for k = 1..=12 is 3 * 78 = 234.
    check(acc == 234);
}
