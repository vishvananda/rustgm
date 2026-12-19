fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Maybe<T>{Nothing,Just(T)}
impl<T:PartialEq> PartialEq for Maybe<T>{fn eq(&self,o:&Maybe<T>)->bool{match (self,o){(Maybe::Just(a),Maybe::Just(b))=>a==b,(Maybe::Nothing,Maybe::Nothing)=>true,_=>false}}}
impl<T:PartialOrd> PartialOrd for Maybe<T>{fn partial_cmp(&self,o:&Maybe<T>)->Option<core::cmp::Ordering>{match (self,o){(Maybe::Just(a),Maybe::Just(b))=>a.partial_cmp(b),(Maybe::Nothing,Maybe::Nothing)=>Some(core::cmp::Ordering::Equal),(Maybe::Nothing,_)=>Some(core::cmp::Ordering::Less),_=>Some(core::cmp::Ordering::Greater)}}}
static TENS:[u8;2]=[20,30];
fn tens(n:usize)->Maybe<&'static u8>{if n<2{Maybe::Just(&TENS[n])}else{Maybe::Nothing}}
fn below<'a>(value:&'a u8)->bool{tens(0)<Maybe::Just(value)}
fn main(){let local=25u8;check(below(&local));check(!below(&TENS[0]));check(tens(1)>=Maybe::Just(&local));check(tens(2)<Maybe::Just(&local));}
