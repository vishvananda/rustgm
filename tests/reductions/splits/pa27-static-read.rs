static mut S:u32=7;static X:u32=unsafe{S};fn main(){let _ = [0][(X != 7) as usize];}
