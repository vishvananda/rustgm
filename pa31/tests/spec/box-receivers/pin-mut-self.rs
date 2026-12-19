// `Pin<&mut Self>` is a transparent pointer, so its slot receives the bare
// data pointer, while `Pin<Box<Self>>` passes the thin box and drops it in
// the concrete method.
pub trait Speak{fn bump(self:Pin<&mut Self>)->u8;fn take(self:Pin<Box<Self>>)->u8;}
impl Speak for Noisy{
    fn bump(self:Pin<&mut Self>)->u8{self.pointer.0=7;self.pointer.0}
    fn take(self:Pin<Box<Self>>)->u8{(*self.pointer).0}
}
#[unsafe(no_mangle)]pub extern "C" fn run()->u8{
    let mut n=Noisy(1);
    let pinned:Pin<&mut Noisy>=Pin{pointer:&mut n};
    let pinned:Pin<&mut dyn Speak>=pinned;
    let bumped=pinned.bump();
    let boxed:Pin<Box<Noisy>>=Pin{pointer:Box::new(Noisy(5))};
    let boxed:Pin<Box<dyn Speak>>=boxed;
    let value=boxed.take();
    match (bumped,n.0){(7,7)=>value,_=>0}
}
