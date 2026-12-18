trait Source{type Item;fn get(&self)->Self::Item;}
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
struct Borrowed<'a>(&'a u8);
impl<'a> Source for Borrowed<'a>{type Item=&'a u8;fn get(&self)->&'a u8{self.0}}
fn source(x:&u8,scale:u8)->impl Source<Item=&u8>{let _=scale;Borrowed(x)}
fn main(){let x=7u8;check(*source(&x,2).get()==7);}
