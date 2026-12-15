struct Wrapped<T>(T);
struct Addend<'a>(&'a u8, fn(&'a u8) -> &'a u8);

trait Combine<T> {
    fn combine(self, value: T) -> u8;
}

impl<'a> Combine<&'a u8> for Addend<'a> {
    fn combine(self, value: &'a u8) -> u8 {
        *(self.1)(self.0) + *value
    }
}

impl<T: Copy> Wrapped<T> {
    fn nested<F: Combine<T>>(self: &&Self, f: F) -> u8 {
        f.combine(self.0)
    }

    fn shared<F: Combine<T>>(&self, f: F) -> u8 {
        f.combine(self.0)
    }

    #[cfg(nested_exclusive)]
    fn exclusive<F: Combine<T>>(self: &&mut Self, f: F) -> u8 {
        f.combine(self.0)
    }
}

fn tuple<T, F: Combine<T>>(value: (T,), f: F) -> u8 {
    f.combine(value.0)
}

fn array<T: Copy, F: Combine<T>>(value: [T; 1], f: F) -> u8 {
    f.combine(value[0])
}

fn shared_tuple<T: Copy, F: Combine<T>>(value: &(T,), f: F) -> u8 {
    f.combine(value.0)
}

fn shared_array<T: Copy, F: Combine<T>>(value: &[T; 1], f: F) -> u8 {
    f.combine(value[0])
}

fn through<'long: 'short, 'short>(
    value: &'long u8,
    data: &'short u8,
    id: fn(&'short u8) -> &'short u8,
) -> u8 {
    let wrapped = Wrapped(value);
    let t = (value,);
    let a = [value];
    tuple(t, Addend(data, id))
        + array(a, Addend(data, id))
        + shared_tuple(&t, Addend(data, id))
        + shared_array(&a, Addend(data, id))
        + Wrapped::shared(&wrapped, Addend(data, id))
        + (&wrapped).nested(Addend(data, id))
}

#[cfg(unrelated)]
fn unrelated<'long, 'short>(
    value: &'long u8,
    data: &'short u8,
    id: fn(&'short u8) -> &'short u8,
) -> u8 {
    let t = (value,);
    tuple(t, Addend(data, id))
}

#[cfg(exclusive)]
fn exclusive<'long: 'short, 'short>(
    value: &mut (&'long u8,),
    data: &'short u8,
    id: fn(&'short u8) -> &'short u8,
) -> u8 {
    fn apply<T: Copy, F: Combine<T>>(value: &mut (T,), f: F) -> u8 {
        f.combine(value.0)
    }
    apply(value, Addend(data, id))
}

#[cfg(nested_exclusive)]
fn nested_exclusive<'long: 'short, 'short>(
    value: &&mut Wrapped<&'long u8>,
    data: &'short u8,
    id: fn(&'short u8) -> &'short u8,
) -> u8 {
    value.exclusive(Addend(data, id))
}

trait Apply<T> {
    fn owned_apply<F: Combine<T>>(self, f: F) -> u8;
    fn shared_apply<F: Combine<T>>(&self, f: F) -> u8;
}

impl<T: Copy> Apply<T> for Wrapped<T> {
    fn owned_apply<F: Combine<T>>(self, f: F) -> u8 {
        f.combine(self.0)
    }

    fn shared_apply<F: Combine<T>>(&self, f: F) -> u8 {
        f.combine(self.0)
    }
}

fn lexical<'long: 'short, 'short>(
    value: &'long u8,
    data: &'short u8,
    id: fn(&'short u8) -> &'short u8,
) -> u8 {
    let wrapped = Wrapped(value);
    wrapped.shared_apply(Addend(data, id)) + wrapped.owned_apply(Addend(data, id))
}

struct Pair<'a, 'b>(fn(&'a u8, &'b u8) -> (&'a u8, &'b u8));

impl<'a, 'b> Combine<((&'a u8, &'b u8),)> for Pair<'a, 'b> {
    fn combine(self, value: ((&'a u8, &'b u8),)) -> u8 {
        let ((a, b),) = value;
        let pair = (self.0)(a, b);
        *pair.0 + *pair.1
    }
}

fn independent<'long: 'a + 'b, 'a, 'b>(
    value: Wrapped<((&'long u8, &'long u8),)>,
    id: fn(&'a u8, &'b u8) -> (&'a u8, &'b u8),
) -> u8 {
    Wrapped::shared(&value, Pair(id))
}

trait Store<T> {
    fn store(self, output: &mut T);
}

impl<T> Store<T> for Wrapped<T> {
    fn store(self, output: &mut T) {
        *output = self.0;
    }
}

fn store<'long: 'short, 'short>(value: Wrapped<&'long u8>, output: &mut &'short u8) {
    value.store(output);
}

fn main() {
    fn id(value: &u8) -> &u8 {
        value
    }
    fn pair<'a, 'b>(a: &'a u8, b: &'b u8) -> (&'a u8, &'b u8) {
        (a, b)
    }
    let outer = 2;
    let inner = 3;
    let result = through(&outer, &inner, id)
        + lexical(&outer, &inner, id)
        + independent(Wrapped(((&outer, &outer),)), pair);
    let mut stored = &inner;
    store(Wrapped(&outer), &mut stored);
    if result != 44 || *stored != 2 {
        let _ = 1 / (result - result);
    }
}
