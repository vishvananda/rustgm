fn read<'a, 'b>(_: &'a u8, _: &'b u8) {
    let get = |pair: &'a &'b u8| -> &'a u8 { *pair };
}

fn main() {}
