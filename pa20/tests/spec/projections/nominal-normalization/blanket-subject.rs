// No impl names `Wrapper`, but `impl<T: Marker> BlockSizeUser for T`
// applies to `Wrapper<U>` through `impl<U> Marker for Wrapper<U>`.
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

trait Marker {}

impl<U> Marker for Wrapper<U> {}

impl<T: Marker> BlockSizeUser for T {
    type BlockSize = u8;
}

fn read<U>(blocks: &[Block<Wrapper<U>>]) -> u8 {
    let bytes: &[Array<u8>] = blocks;
    bytes[1].0
}

fn main() {
    check(read::<u32>(&[Array(1), Array(2)]) == 2);
}
