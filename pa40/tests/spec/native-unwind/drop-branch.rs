#![no_main]
unsafe extern "C" {
    fn trace(byte: u8);
}

struct Row(u8);

impl Drop for Row {
    fn drop(&mut self) {
        unsafe { trace(self.0) }
    }
}

fn slot(row: &mut Row) -> &mut Row {
    row
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn replace_branch(direct: bool) {
    let mut data = Row(b'A');
    let source = slot(&mut data);
    let target = if direct { source } else { slot(source) };
    *slot(target) = Row(b'B');
}
