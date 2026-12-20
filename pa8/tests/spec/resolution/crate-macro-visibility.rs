mod tools {
    macro_rules! local {
        () => { struct Entry; };
    }
    pub use local;
}

fn main() {}
