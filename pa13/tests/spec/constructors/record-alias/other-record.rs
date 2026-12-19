struct First { n: u32 }
struct Other { n: u32 }
type Receipt = First;

fn main() {
    let Receipt { n } = Other { n: 42 };
    let _ = n;
}
