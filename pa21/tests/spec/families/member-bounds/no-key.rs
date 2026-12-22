trait Key {
    type Id;
}
trait Lookup<I> {}

trait Index {
    type Map<K>: Lookup<K::Id>;
}

fn main() {}
