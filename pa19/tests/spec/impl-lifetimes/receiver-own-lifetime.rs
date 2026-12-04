fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
struct F<'a>{t:&'a u8}struct D<'a>{f:F<'a>}impl<'a> D<'a>{fn c(&'a self)->u8{*self.f.t}fn h(&self)->bool{self.c()==3}}fn main(){let v=3u8;let d=D{f:F{t:&v}};check(d.h());}
