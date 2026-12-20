fn main() {
    let v = String::new();
    let f = async {
        drop(v);
    };
    drop(v);
    drop(f);
}
