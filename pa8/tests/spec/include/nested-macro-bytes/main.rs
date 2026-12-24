mod helper;

macro_rules! load {
    ($path:literal) => {
        helper::read_bytes!($path)
    };
}

const BYTES: &[u8; 4] = load!("payload.bin");

fn main() {
    let _ = BYTES;
}
