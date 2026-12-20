trait Source {
    type Value;
    fn read(&mut self) -> (Self::Value,);
}

struct Call<'a, F>(&'a u8, F);

impl<'a, F: FnMut(&'a u8) -> B, B> Source for Call<'a, F> {
    type Value = B;
    fn read(&mut self) -> (B,) {
        ((self.1)(self.0),)
    }
}

trait Pack {
    type Inner;
    fn take(self) -> Self::Inner;
}

impl<T> Pack for (T,) {
    type Inner = T;
    fn take(self) -> T {
        self.0
    }
}

trait Unpack {
    type Out;
    fn unpack(self) -> Self::Out;
}

impl<T> Unpack for (T,) {
    type Out = T;
    fn unpack(self) -> T {
        self.0
    }
}

struct Indirect<S>(S);

impl<S: Source<Value: Pack<Inner = T>>, T: Unpack> Source for Indirect<S> {
    type Value = T::Out;
    fn read(&mut self) -> (Self::Value,) {
        (self.0.read().0.take().unpack(),)
    }
}

fn id<'a>(x: &'a u8) -> ((&'a u8,),)
where
    'a: 'a,
{
    ((x,),)
}

fn run(n: &u8) -> &u8 {
    Indirect(Call(n, id)).read().0
}

fn main() {
    let n = 7;
    let _ = 1 / ((*run(&n) == 7) as i32);
}
