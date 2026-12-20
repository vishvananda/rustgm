struct Header([u8; 4]);
trait Source<'a>: Copy {}
impl<'a> Source<'a> for &'a [u8] {}
struct Table<'a> {
    headers: &'a [Header],
}
#[cfg_attr(not(limited), derive(Clone, Copy))]
struct Pool<'a, R: Source<'a>> {
    names: &'a [u8],
    source: R,
}

#[cfg(limited)]
trait Marker {}
#[cfg(limited)]
impl<'a, R: Source<'a> + Marker> Copy for Pool<'a, R> {}
#[cfg(limited)]
impl<'a, R: Source<'a> + Marker> Clone for Pool<'a, R> {
    fn clone(&self) -> Self {
        *self
    }
}
impl Header {
    fn name<'a, R: Source<'a>>(&'a self, strings: Pool<'a, R>) -> Result<&'a [u8], ()> {
        if strings.names.is_empty() {
            Err(())
        } else {
            Ok(&self.0)
        }
    }
}
impl<'a> Table<'a> {
    fn enumerate(&self) -> impl Iterator<Item = (usize, &'a Header)> {
        self.headers.iter().enumerate().map(|(i, h)| (i + 1, h))
    }
    fn find<R: Source<'a>>(
        &self,
        strings: Pool<'a, R>,
        name: &[u8],
    ) -> Option<(usize, &'a Header)> {
        self.enumerate()
            .find(|(_, section)| section.name(strings) == Ok(name))
    }
}
fn main() {
    let headers = [Header(*b"prev"), Header(*b"next")];
    let table = Table { headers: &headers };
    let (n, _) = table
        .find(
            Pool {
                names: b"hi",
                source: b"".as_slice(),
            },
            b"next",
        )
        .unwrap();
    assert_eq!(n, 2);
}
