fn walk(head: &mut (u8, u8)) {
    let mut cursor = head;
    let reborrow = &mut *cursor;
    cursor = &mut *reborrow;
    let again = &mut *reborrow;
    again.0 = 1;
    cursor.1 = 2;
}

fn main() {
    let mut pair = (0, 1);
    walk(&mut pair);
}
