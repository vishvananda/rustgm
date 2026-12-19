fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Maybe<T>{Nothing,Just(T)}
impl<T:PartialEq> PartialEq for Maybe<T>{fn eq(&self,o:&Maybe<T>)->bool{match (self,o){(Maybe::Just(a),Maybe::Just(b))=>a==b,(Maybe::Nothing,Maybe::Nothing)=>true,_=>false}}}
static TENS:[u8;2]=[20,30];
fn word(n:u32)->Maybe<&'static str>{if n==2{Maybe::Just("twenty")}else{Maybe::Nothing}}
fn tens(n:usize)->Maybe<&'static u8>{if n<2{Maybe::Just(&TENS[n])}else{Maybe::Nothing}}
fn named<'a>(text:&'a str)->bool{word(2)==Maybe::Just(text)}
fn unnamed<'a>(text:&'a str)->bool{word(2)!=Maybe::Just(text)}
fn main(){check(named("twenty"));check(!named("thirty"));check(unnamed("thirty"));let local=30u8;check(tens(1)==Maybe::Just(&local));check(tens(0)!=Maybe::Just(&local));check(Maybe::Just(&local)==tens(1));}
