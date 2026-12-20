trait Split {
    type Byte;
}

struct Code;
impl Split for Code {
    type Byte = u8;
}

trait Encode {
    type Output: Split;
}
impl<'a> Encode for &'a [u8] {
    type Output = Code;
}
impl<'a> Encode for &'a str {
    type Output = <&'a [u8] as Encode>::Output;
}

// Each argument introduces its own lifetime for &str.
fn add(
    x: <<&str as Encode>::Output as Split>::Byte,
    y: <<&str as Encode>::Output as Split>::Byte,
) -> u8 {
    x + y
}

fn main() {
    let _ = 1 / ((add(20u16, 22) == 42) as u8);
}
