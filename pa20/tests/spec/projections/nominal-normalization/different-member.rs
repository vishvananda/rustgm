// The wrapper impl gives `u8`, not the inner `T::BlockSize`, so the
// normalized `Block<Wrapper<T>>` is not `Block<T>` (E0308).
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

impl<T: BlockSizeUser> BlockSizeUser for Wrapper<T> {
    type BlockSize = u8;
}

fn forward<T: BlockSizeUser>(blocks: &[Block<Wrapper<T>>]) -> &[Block<T>] {
    blocks
}

fn main() {}
