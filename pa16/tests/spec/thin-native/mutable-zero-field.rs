struct One([u8;0]);
fn f()->&'static mut [u8;0]{&mut One([]).0}fn main(){let _=f();}
