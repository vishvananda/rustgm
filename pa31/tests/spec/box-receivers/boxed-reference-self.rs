// `&Box<Self>` is a receiver, but an object's pointer cannot be rebuilt into
// one, so `Speak` is not dyn compatible (E0038).
pub trait Speak{fn peek(self:&Box<Self>)->u8;}
impl Speak for Noisy{fn peek(self:&Box<Self>)->u8{(**self).0}}
#[unsafe(no_mangle)]pub extern "C" fn run()->u8{let b:Box<dyn Speak>=Box::new(Noisy(4));b.peek()}
