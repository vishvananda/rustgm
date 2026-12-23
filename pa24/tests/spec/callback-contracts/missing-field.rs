struct Reader<'a, T, F: Fn(&'a T) -> u8>(&'a u8, T, F);

fn main() {}
