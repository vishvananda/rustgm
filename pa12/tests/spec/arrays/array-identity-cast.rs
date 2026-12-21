fn empty(_: [bool; 0]) {}

fn main() {
    let flags = [] as [bool; 0];
    empty(flags);
    let pair = [4, 9] as [u16; 2];
    let copies = [pair[1]; 2] as [u16; 2];
    let _ = 1 / ((pair[0] == 4 && copies[0] == 9 && copies[1] == 9) as i32);
}
