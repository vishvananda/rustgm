struct Slot<'a,T>{first:&'a mut [T]}
fn put<'a,T>(slot:&mut Slot<'a,T>,x:&'a mut [T]){slot.first=x;}
fn fill<'a,T>(slot:&mut Slot<'a,T>){let mut i=0u8;while i<2{put(slot,&mut []);i+=1;}}
fn main(){let mut a=[1u8];let mut s=Slot{first:&mut a};fill(&mut s);let _=s.first;}
