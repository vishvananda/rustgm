// These pointers are never dereferenced.
struct Shared<T>(*const T);
unsafe impl<T: Send + Sync> Send for Shared<T> {}
unsafe impl<T: Send + Sync> Sync for Shared<T> {}

trait Gate {}
impl<T: Send> Gate for T {}

struct Guarded<T>(*const T);
unsafe impl<T: Gate> Send for Guarded<T> {}
unsafe impl<T: Gate> Sync for Guarded<T> {}

struct Root(Guarded<Link>);
struct Link(Shared<Root>);

trait Payload {}
impl<T: Send + Sync> Payload for T {}

fn require<T: Payload>() {}

fn main() {
    require::<Root>();
}
