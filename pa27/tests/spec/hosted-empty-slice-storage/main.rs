use std::hint::black_box;

#[repr(align(64))]
struct Block(u8);

struct Row {
    blocks: &'static [Block],
    words: Option<&'static [u32]>,
}

const BLANK: Row = Row {
    blocks: &[],
    words: Some(&[]),
};

static ROWS: [Row; 3] = [
    BLANK,
    Row {
        words: None,
        ..BLANK
    },
    Row {
        blocks: &[Block(19)],
        ..BLANK
    },
];

#[repr(C)]
struct Table {
    prefix: u64,
    marker: [u32; 0],
    data: [u32; 2],
}

static TABLE: Table = Table {
    prefix: 1,
    marker: [],
    data: [7, 11],
};

static MARKER: &[u32] = &TABLE.marker;
// The one-past pointer is aligned and the slice reads no bytes.
static END: &[u32] = unsafe { std::slice::from_raw_parts(TABLE.data.as_ptr().add(2), 0) };
static UNITS: &[()] = &[(); 5];

fn main() {
    let rows = black_box(&ROWS);
    for row in &rows[..2] {
        assert!(row.blocks.is_empty());
        let address = black_box(row.blocks.as_ptr() as usize);
        assert!(address != 0 && address % 64 == 0);
    }
    assert!(matches!(rows[0].words, Some([])));
    assert!(rows[1].words.is_none());
    assert_eq!(rows[2].blocks[0].0, 19);

    let data = black_box(&TABLE).data.as_ptr();
    assert_eq!(black_box(MARKER).as_ptr(), data);
    assert_eq!(black_box(END).as_ptr(), data.wrapping_add(2));
    assert_eq!(black_box(UNITS).len(), 5);
}
