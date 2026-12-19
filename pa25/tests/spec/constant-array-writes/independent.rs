// Each call writes its own local array. Completing one initializer
// must not change the amount that a later call can write.
const fn read_back(n: u8) -> u8 {
    let mut bytes = [0u8; 524_289];
    bytes[1] = n;
    bytes[524_288] = n + 1;
    bytes[1] + bytes[524_288]
}

const A: u8 = read_back(1);
const B: u8 = read_back(2);

fn main() {
    if A != 3 || B != 5 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}
