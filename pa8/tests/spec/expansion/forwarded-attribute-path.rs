macro_rules! annotate {
    ($path:path) => {
        #[$path]
        fn answer() -> u8 { 42 }
    };
}

annotate!(inline);

fn main() {
    let _ = answer();
}
