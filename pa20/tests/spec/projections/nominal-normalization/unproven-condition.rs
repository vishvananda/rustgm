// The wrapper impl requires `T: Inner`, which `T: BlockSizeUser` does not
// prove, so `Wrapper<T>: BlockSizeUser` does not hold (E0277).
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

trait Inner {}

impl<T: BlockSizeUser + Inner> BlockSizeUser for Wrapper<T> {
    type BlockSize = T::BlockSize;
}

fn forward<T: BlockSizeUser>(blocks: &[Block<Wrapper<T>>]) -> &[Block<T>] {
    blocks
}

fn main() {}
