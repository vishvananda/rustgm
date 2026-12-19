// The wrapper impl's member is concrete, so `Block<Wrapper<T>>` is
// `Array<u8>` for every `T`, in a parameter and in a result.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct Array<N>(N);

trait BlockSizeUser {
    type BlockSize;
}

type Block<B> = Array<<B as BlockSizeUser>::BlockSize>;

struct Wrapper<T>(T);

impl<T> BlockSizeUser for Wrapper<T> {
    type BlockSize = u8;
}

fn read<T>(block: &Block<Wrapper<T>>) -> u8 {
    let bytes: &Array<u8> = block;
    bytes.0
}

fn make<T>(byte: u8) -> Block<Wrapper<T>> {
    Array(byte)
}

fn main() {
    check(read::<u16>(&Array(8)) == 8);
    check(make::<bool>(9).0 == 9);
}
