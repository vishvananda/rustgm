fn seven()->u8{7}
trait Look{fn look(&self)->&[u8];}impl Look for [u8;1]{fn look(&self)->&[u8]{self}}
fn called<'a>()->&'a [u8]{[seven()].look()}
fn main(){let _=called();}
