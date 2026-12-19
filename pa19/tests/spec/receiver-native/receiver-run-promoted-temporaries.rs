fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
trait Walk<T>{fn walk(&mut self)->&mut [T];}impl<T> Walk<T> for [T]{fn walk(&mut self)->&mut [T]{self}}
trait View{fn view(&mut self)->&mut [u8];}impl View for [u8;0]{fn view(&mut self)->&mut [u8]{self}}
trait Look{fn look(&self)->&[u8];}impl Look for [u8;3]{fn look(&self)->&[u8]{self}}
struct Cursor<'a,T>{items:&'a mut [T],seen:&'a [u8]}
impl<'a,T> Cursor<'a,T>{fn new()->Cursor<'a,T>{Cursor{items:[].walk(),seen:[1,2,3].look()}}}
fn named<'a>()->&'a mut [u8]{[5;0].view()}fn empty<'a>()->&'a mut [u8]{[].view()}
fn none(s:&mut [u16])->bool{match s{[]=>true,_=>false}}fn zero(s:&mut [u8])->bool{match s{[]=>true,_=>false}}
fn main(){let c:Cursor<'static,u16>=Cursor::new();check(none(c.items)&&c.seen[2]==3);check(zero(named())&&zero(empty()));}
