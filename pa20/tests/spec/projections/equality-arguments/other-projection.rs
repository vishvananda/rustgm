trait Call<A> {
    type Out;
}
trait Score {}
trait Get {
    type Output;
    type Other;
}
trait Pick: Get {
    fn pick<F, X>(&self, _f: &F)
    where
        F: Call<Self::Output, Out = X>,
        X: Score,
    {
    }
    // A premise for a different projection proves nothing about `pick`'s.
    fn pick_other<F, X>(&self, f: &F)
    where
        F: Call<Self::Other, Out = X>,
        X: Score,
    {
        self.pick(f)
    }
}
fn main() {}
