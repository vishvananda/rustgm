use base::Names;

// Nothing gives `T: 'static`, which `Names<T>` requires.
struct Mine<T>(Names<T>);

fn main() {
    let mine = Mine(Names { flags: &[1u8], index: 0 });
    let _ = mine.0.index;
}
