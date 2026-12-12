fn nonempty<T>(a:&[T])->usize{match a{[]=>0,_=>1}}
trait Family{type Out;}
#[derive(Copy,Clone)]struct Wrap<T>(T);impl<T>Wrap<T>{fn get(&self)->u8{23}}
fn probe<R:Family>(w:&[Wrap<R::Out>])->usize{nonempty(w)}
fn main(){}
