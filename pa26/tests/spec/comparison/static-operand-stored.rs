fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Maybe<T>{Nothing,Just(T)}
impl<T:PartialEq> PartialEq for Maybe<T>{fn eq(&self,o:&Maybe<T>)->bool{match (self,o){(Maybe::Just(a),Maybe::Just(b))=>a==b,(Maybe::Nothing,Maybe::Nothing)=>true,_=>false}}}
static TEN:u8=10;
fn tens()->Maybe<&'static u8>{Maybe::Just(&TEN)}
fn main(){let mut slot:Maybe<&'static u8>=tens();let local=10u8;let probe=Maybe::Just(&local);check(tens()==probe);check(slot==tens());slot=probe;check(slot==tens());}
