fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
struct S<'a,T>(&'a T);impl<'a,T> S<'a,T>{fn get(&'a self)->&'a T{self.0}fn both(&self)->(&T,&T){(self.get(),self.get())}}fn main(){let v=4u8;let s=S(&v);let (a,b)=s.both();check(*a+*b==8);}
