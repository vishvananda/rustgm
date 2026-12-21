trait Gather<T> {
    fn gather(x: T) -> Self;
}
impl<T: Send> Gather<T> for Vec<T> {
    fn gather(x: T) -> Self {
        vec![x]
    }
}
impl<C, T: Send, E: Send> Gather<Result<T, E>> for Result<C, E>
where
    C: Gather<T>,
{
    fn gather(x: Result<T, E>) -> Self {
        x.map(C::gather)
    }
}
struct Map<I, F>(I, F);
impl<I: Stream, F: Fn(I::Item) -> R + Send + Sync, R: Send> Stream for Map<I, F> {
    type Item = F::Output;
    fn item(self) -> Self::Item {
        (self.1)(self.0.item())
    }
}
trait Stream: Sized {
    type Item;
    fn item(self) -> Self::Item;
    fn map<F: Fn(Self::Item) -> R + Send + Sync, R: Send>(self, f: F) -> Map<Self, F> {
        Map(self, f)
    }
    fn collect<C: Gather<Self::Item>>(self) -> C {
        C::gather(self.item())
    }
}
struct One<T>(T);
impl<T> Stream for One<T> {
    fn item(self) -> T {
        self.0
    }
    type Item = T;
}
struct Value(u32);
impl Value {
    fn val(&self) -> u32 {
        self.0
    }
}
type Fall<T> = Result<T, ()>;
fn sum_values() -> Fall<u32> {
    let run = |p: &u32| -> Fall<Option<Value>> { Ok(Some(Value(*p))) };
    let outputs = One(&4u32).map(|x| run(x)).collect::<Fall<Vec<_>>>()?;
    let mut sum = 0;
    for v in outputs.iter() {
        let Some(v) = v else { continue };
        sum += v.val();
    }
    let inferred = One(&3u32)
        .map(|x| Ok(Some(Value(*x))))
        .collect::<Fall<Vec<_>>>()?;
    for v in inferred.iter() {
        let Some(v) = v else { continue };
        sum += v.val();
    }
    #[cfg(wrong)]
    let _: &Vec<Option<u32>> = &outputs;
    Ok(sum)
}
fn main() {
    println!("{:?}", sum_values());
}
