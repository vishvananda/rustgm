fn main() {
    let mut v = 1u32;
    let f = async {
        v += 1;
    };
    let g = async {
        v += 2;
    };
    drop(f);
    drop(g);
}
