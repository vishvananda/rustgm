// crypto-common's `Block<B> = Array<u8, <B as BlockSizeUser>::BlockSize>`
// projects from the alias's parameter.
pub trait BlockSizeUser {
    type BlockSize;
}

pub struct Cell<N>(pub N);

pub type Block<B> = Cell<<B as BlockSizeUser>::BlockSize>;

pub trait UpdateCore: BlockSizeUser {
    fn update_blocks(&mut self, blocks: &[Block<Self>]);
}

pub fn first<B: BlockSizeUser>(blocks: &[Block<B>]) -> &Block<B> {
    &blocks[0]
}
