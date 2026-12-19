struct Slot<'a,T>{first:&'a mut [T]}
fn put<'a,T>(slot:&mut Slot<'a,T>,x:&'a mut [T]){slot.first=x;}
fn fill<'a>(slot:&mut Slot<'a,u8>){let mut i=0u8;while i<2{put(slot,&mut [1]);i+=1;}}
fn main(){let mut a=[1u8];let mut s=Slot{first:&mut a};fill(&mut s);let _=s.first;}
