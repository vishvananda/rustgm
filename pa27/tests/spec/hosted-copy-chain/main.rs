type Row = [u64; 4];

#[inline(never)]
fn consume(row: Row) -> u64 {
    row[0] + 2 * row[1] + 4 * row[2] + 8 * row[3]
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn pass_row(input: &Row) -> u64 {
    let first = *input;
    let second = first;
    consume(second)
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn choose_row(input: Result<Row, Row>) -> u64 {
    let row = match input {
        Ok(row) => row,
        Err(row) => row,
    };
    consume(row)
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn snapshots(live: &mut Row) -> (Row, Row) {
    let first = *live;
    let ptr = &raw mut live[1];
    // The pointer designates the second element of the live record.
    unsafe { *ptr = 17 };
    let second = *live;
    live[2] = 23;
    (first, second)
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn slide(values: &mut [u64; 5], forward: bool) {
    let p = values.as_mut_ptr();
    let left = p.cast::<Row>();
    // Both four-word windows are inside this array. They overlap, so
    // the assignment must save the source before it changes any word.
    unsafe {
        let right = p.add(1).cast::<Row>();
        if forward {
            *right = *left;
        } else {
            *left = *right;
        }
    }
}

#[inline(never)]
fn pair(input: &[u8; 2]) -> Option<u8> {
    let first = *input;
    let second = first;
    match second {
        [1, value] => Some(value),
        _ => None,
    }
}

fn main() {
    let bytes = [0u8, 1, 0x80, 0xff];
    // Each pointer covers two bytes. The middle window need only be
    // byte aligned. Reading the pair must preserve both bytes.
    unsafe {
        assert_eq!(pair(&*bytes.as_ptr().cast::<[u8; 2]>()), None);
        assert_eq!(pair(&*bytes.as_ptr().add(1).cast::<[u8; 2]>()), Some(0x80));
        assert_eq!(pair(&*bytes.as_ptr().add(2).cast::<[u8; 2]>()), None);
    }
    let mut live = [1, 2, 3, 4];
    assert_eq!(pass_row(&live), 49);
    assert_eq!(choose_row(Ok(live)), 49);
    assert_eq!(choose_row(Err([4, 3, 2, 1])), 26);
    let (first, second) = snapshots(&mut live);
    assert_eq!(first, [1, 2, 3, 4]);
    assert_eq!(second, [1, 17, 3, 4]);
    assert_eq!(live, [1, 17, 23, 4]);
    let mut window = [1, 2, 3, 4, 5];
    slide(&mut window, true);
    assert_eq!(window, [1, 1, 2, 3, 4]);
    slide(&mut window, false);
    assert_eq!(window, [1, 2, 3, 4, 4]);
    println!("copy chains ok");
}
