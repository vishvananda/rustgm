fn once<'a,F:FnOnce()->&'a mut u8>(f:F)->&'a mut u8{f()}
fn main(){let mut n=1u8;let r=&mut n;let y=once(move||{*r+=1;&mut *r});*y=3;let _=n;}
