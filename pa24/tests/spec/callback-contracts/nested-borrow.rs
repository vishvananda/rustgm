fn read<'a, 'b: 'a>(first: &'a u8, second: &'b u8) -> u8 {
    let get = |pair: &'a &'b u8| -> &'a u8 { *pair };
    *first + *second
}

fn main() {
    let _ = 1 / (read(&19, &23) == 42) as u8;
}
