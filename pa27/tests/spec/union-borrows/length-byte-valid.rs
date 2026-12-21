union Word {
    word: u16,
    bytes: [u8; 2],
}

const COUNT: usize = {
    let mut value = Word { word: 0 };
    let bytes = &raw mut value.bytes;
    unsafe {
        (*bytes)[1] = 0xab;
        (value.word >> 8) as usize
    }
};

fn main() {
    let _: [u8; 171] = [0; COUNT];
}
