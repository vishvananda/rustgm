// A premise naming `Wrapper<T>: BlockSizeUser` precedes the impl, so the
// projection stays rigid and is not `Block<T>` (E0308).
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
    type BlockSize = T::BlockSize;
}

fn forward<T: BlockSizeUser>(blocks: &[Block<Wrapper<T>>]) -> &[Block<T>]
where
    Wrapper<T>: BlockSizeUser,
{
    blocks
}

fn main() {}
