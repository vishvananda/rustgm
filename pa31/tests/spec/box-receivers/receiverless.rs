// `make` has no receiver and no `where Self: Sized`, so `Speak` is not dyn
// compatible (E0038).
pub trait Speak{fn make()->u8;fn speak(&self)->u8;}
impl Speak for Noisy{fn make()->u8{1}fn speak(&self)->u8{self.0}}
#[unsafe(no_mangle)]pub extern "C" fn run()->u8{let b:Box<dyn Speak>=Box::new(Noisy(4));(*b).speak()}
