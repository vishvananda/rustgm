trait Source{type Item;fn get(&self)->Self::Item;}
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
struct Borrowed<'a>(&'a u8);
impl<'a> Source for Borrowed<'a>{type Item=&'a u8;fn get(&self)->&'a u8{self.0}}
struct Holder{value:u8}
impl Holder{fn source(&self)->impl Source<Item=&u8>{Borrowed(&self.value)}}
fn main(){let s;{let h=Holder{value:7};s=h.source();}check(*s.get()==7);}
