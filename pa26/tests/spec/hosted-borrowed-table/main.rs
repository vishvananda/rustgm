trait Source<'a>: Copy {}
impl<'a> Source<'a> for &'a [u8] {}
trait Header: 'static {}
impl Header for u32 {}

struct Directory<'a, R: Source<'a>, H: Header> {
    source: R,
    header: &'a H,
    names: &'a [[u8; 4]],
}
struct Entry<'a, 's, R: Source<'a>, H: Header> {
    directory: &'s Directory<'a, R, H>,
    key: &'a [u8; 4],
}
trait Named<'a> {
    fn name(&self) -> Result<&'a [u8], ()>;
}
impl<'a, R: Source<'a>, H: Header> Named<'a> for Entry<'a, '_, R, H> {
    fn name(&self) -> Result<&'a [u8], ()> {
        Ok(self.key)
    }
}
struct Entries<'a, 's, R: Source<'a>, H: Header> {
    directory: &'s Directory<'a, R, H>,
    names: std::slice::Iter<'a, [u8; 4]>,
}
impl<'a, 's, R: Source<'a>, H: Header> Iterator for Entries<'a, 's, R, H> {
    type Item = Entry<'a, 's, R, H>;
    fn next(&mut self) -> Option<Self::Item> {
        self.names.next().map(|key| Entry {
            directory: self.directory,
            key,
        })
    }
}
trait Lookup<'a> {
    type Item<'s>: Named<'a>
    where
        Self: 's,
        'a: 's;
    type Iter<'s>: Iterator<Item = Self::Item<'s>>
    where
        Self: 's,
        'a: 's;
    fn all(&self) -> Self::Iter<'_>;
    fn get<'s>(&'s self, name: &[u8]) -> Option<Self::Item<'s>>;
    fn default_get<'s>(&'s self, name: &[u8]) -> Option<Self::Item<'s>> {
        self.all().find(|entry| entry.name() == Ok(name))
    }
}
impl<'a, R: Source<'a>, H: Header> Lookup<'a> for Directory<'a, R, H> {
    type Item<'s>
        = Entry<'a, 's, R, H>
    where
        Self: 's,
        'a: 's;
    type Iter<'s>
        = Entries<'a, 's, R, H>
    where
        Self: 's,
        'a: 's;
    fn all(&self) -> Entries<'a, '_, R, H> {
        Entries {
            directory: self,
            names: self.names.iter(),
        }
    }
    fn get<'s>(&'s self, name: &[u8]) -> Option<Entry<'a, 's, R, H>> {
        self.all().find(|entry| entry.name() == Ok(name))
    }
}

fn main() {
    let names = [*b"prev", *b"next"];
    let directory = Directory {
        source: b"tree".as_slice(),
        header: &11,
        names: &names,
    };
    let previous = directory.default_get(b"prev").unwrap();
    assert_eq!(previous.name().unwrap(), b"prev");
    #[cfg(default_escape)]
    let _: &'static Directory<'_, _, _> = previous.directory;
    assert!(directory.default_get(b"none").is_none());
    let selected: Option<Entry<'_, '_, &[u8], u32>> = {
        let query = *b"next";
        directory.get(&query)
    };
    let entry: Entry<'_, '_, &[u8], u32> = selected.unwrap();
    #[cfg(escape)]
    let _: &'static Directory<'_, _, _> = entry.directory;
    assert_eq!(entry.directory.names.len(), 2);
    assert_eq!(entry.name().unwrap(), b"next");
}
