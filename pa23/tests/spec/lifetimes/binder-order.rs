trait Pair<'a, 'b> {}
trait Single<'a> {}
trait Visit {
    fn visit(&self) {}
}

impl Visit for dyn for<'a, 'b> Pair<'a, 'b> {}
impl Visit for dyn for<'a, 'b> Single<'b> {}

fn visit(pair: &(dyn for<'a, 'b> Pair<'b, 'a> + 'static), single: &(dyn for<'a> Single<'a> + 'static)) {
    pair.visit();
    single.visit();
}

fn main() {}
