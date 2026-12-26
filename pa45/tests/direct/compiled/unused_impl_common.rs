pub trait Kind<T> {
    fn kind_id(&self) -> u32;
}

impl Kind<u8> for () {
    fn kind_id(&self) -> u32 {
        7
    }
}
