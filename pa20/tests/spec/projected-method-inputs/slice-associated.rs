fn nonempty<T>(a:&[T])->usize{match a{[]=>0,_=>1}}
trait Family{type Out;}
fn probe<R:Family>(w:&[R::Out])->usize{nonempty(w)}
fn main(){}
