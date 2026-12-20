trait Value {}
trait Source<T> {}
fn read(source: impl Source<impl Value>) {}
fn main() {}
