pub struct TreeEntry<'tree>(pub &'tree u8);

type TreeWalkCb<'a, T> = dyn FnMut(&str, &TreeEntry<'_>) -> T + 'a;

struct TreeWalkCbData<'a, T> {
    callback: &'a mut TreeWalkCb<'a, T>,
}

fn walk<C, T>(mut callback: C, name: &str, v: u8) -> T
where
    C: FnMut(&str, &TreeEntry<'_>) -> T,
{
    let data = TreeWalkCbData {
        callback: &mut callback,
    };
    let entry = TreeEntry(&v);
    (data.callback)(name, &entry)
}

#[cfg(wrong_sig)]
fn bad_walk<C, T>(mut callback: C)
where
    C: FnMut(i32) -> T,
{
    let _data = TreeWalkCbData {
        callback: &mut callback,
    };
}

pub trait TryWithError<MappedInner> {
    type Inner;
    type Mapped;
    fn map<F: FnOnce(Self::Inner) -> MappedInner>(self, f: F) -> Self::Mapped;
}

struct ErrWrap(u32);
impl TryWithError<u32> for ErrWrap {
    type Inner = u32;
    type Mapped = u32;
    fn map<F: FnOnce(u32) -> u32>(self, f: F) -> u32 {
        f(self.0)
    }
}

fn map_nested<E: TryWithError<u32>>(r: Result<u32, E>) -> Result<u32, E::Mapped> {
    r.map_err(|err| err.map(|src| { drop(src); 9 }))
}

fn main() {
    let mut acc = 0usize;
    let out = walk(|s, e| { acc += s.len() + *e.0 as usize; acc }, "abc", 4);
    let mapped = map_nested::<ErrWrap>(Err(ErrWrap(5))).unwrap_err();
    println!("{} {}", out, mapped);
}
