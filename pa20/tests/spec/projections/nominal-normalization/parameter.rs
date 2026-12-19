// `<Wrapper<T> as BlockSizeUser>::BlockSize` names a parameter, so it is
// not normalized where it is written. The body normalizes the parameter and
// result types in its own environment, where `T: BlockSizeUser` proves the
// wrapper impl's condition, so `Block<Wrapper<T>>` is `Block<T>` below a
// slice, a reference and a field.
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

struct Byte;

impl BlockSizeUser for Byte {
    type BlockSize = u8;
}

fn first<T: BlockSizeUser>(blocks: &[Block<T>]) -> &Block<T> {
    &blocks[0]
}

fn forward<T: BlockSizeUser>(blocks: &[Block<Wrapper<T>>]) -> &Block<T> {
    first::<T>(blocks)
}

fn unwrap<T: BlockSizeUser>(block: Block<Wrapper<T>>) -> Block<T> {
    block
}

fn rewrap<T: BlockSizeUser>(block: Block<T>) -> Block<Wrapper<T>> {
    block
}

fn main() {
    let blocks = [Array(4u8), Array(5u8)];
    check(forward::<Byte>(&blocks).0 == 4);
    check(unwrap::<Byte>(Array(6)).0 == 6);
    check(rewrap::<Byte>(Array(7)).0 == 7);
}
