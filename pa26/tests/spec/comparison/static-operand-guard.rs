fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
enum Maybe<T>{Nothing,Just(T)}
impl<T:PartialEq> PartialEq for Maybe<T>{fn eq(&self,o:&Maybe<T>)->bool{match (self,o){(Maybe::Just(a),Maybe::Just(b))=>a==b,(Maybe::Nothing,Maybe::Nothing)=>true,_=>false}}}
fn word(n:u32)->Maybe<&'static str>{if n==2{Maybe::Just("twenty")}else if n==3{Maybe::Just("thirty")}else{Maybe::Nothing}}
fn parse<'a>(text:&'a str)->u32{let mut found=0;let mut tens=2;while tens<=3{match tens{n if word(n)==Maybe::Just(text)=>found=n*10,_=>{}}tens+=1;}found}
fn main(){check(parse("thirty")==30);check(parse("twenty")==20);check(parse("forty")==0);}
