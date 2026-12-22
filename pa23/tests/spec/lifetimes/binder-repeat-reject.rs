trait Pair<'a, 'b> {}
trait Visit {
    fn visit(&self) {}
}

impl Visit for dyn for<'a, 'b> Pair<'a, 'b> {}

fn visit(pair: &(dyn for<'a> Pair<'a, 'a> + 'static)) {
    pair.visit();
}

fn main() {}
