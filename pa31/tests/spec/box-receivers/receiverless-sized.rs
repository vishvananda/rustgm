// `where Self: Sized` exempts `make` from the object, which can still call
// `take`.
pub trait Speak{fn make()->u8 where Self:Sized;fn take(self:Box<Self>)->u8;}
impl Speak for Noisy{fn make()->u8{6}fn take(self:Box<Self>)->u8{(*self).0}}
#[unsafe(no_mangle)]pub extern "C" fn run()->u8{let b:Box<dyn Speak>=Box::new(Noisy(Noisy::make()));b.take()}
