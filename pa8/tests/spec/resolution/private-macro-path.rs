mod tools {
    macro_rules! local {
        () => { struct Entry; };
    }
    use local;
}

tools::local! {}

fn main() {}
