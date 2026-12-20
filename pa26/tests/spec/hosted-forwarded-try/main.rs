#[derive(Clone)]
struct Bag<T> {
    item: T,
    extra: Vec<T>,
}
enum Error {
    Bad,
}
impl<T> Bag<T> {
    fn convert<R, E>(&self, mut f: impl FnMut(&T) -> Result<R, E>) -> Result<Bag<R>, E> {
        Ok(Bag {
            item: f(&self.item)?,
            extra: self.extra.iter().map(&mut f).collect::<Result<_, _>>()?,
        })
    }
}

fn run(
    input: &Option<Bag<u32>>,
    mut source: impl FnMut(&u32) -> Result<u8, Error>,
) -> Result<Option<Bag<u8>>, Error> {
    let out = input
        .as_ref()
        .map(|entry| {
            let mut taken = entry.clone();
            let extra = std::mem::take(&mut taken.extra);
            #[cfg(not(wrong_error))]
            let mut result = taken.convert(&mut source)?;
            #[cfg(wrong_error)]
            let mut result = taken.convert::<u8, u32>(&mut source)?;
            let mut bind = |items: &[u32], enabled| {
                items
                    .iter()
                    .map(|value| Ok(if enabled { 0 } else { source(value)? }))
                    .collect::<Result<Vec<_>, Error>>()
            };
            result.extra = bind(&extra, false)?;
            Ok(result)
        })
        .transpose()?;
    Ok(out)
}

fn main() {
    let answer = run(
        &Some(Bag {
            item: 41,
            extra: vec![42],
        }),
        |n| Ok(*n as u8),
    );
    assert!(matches!(answer, Ok(Some(Bag { item: 41, extra })) if extra == [42]));
    assert!(matches!(
        run(
            &Some(Bag {
                item: 0,
                extra: vec![]
            }),
            |_| Err(Error::Bad)
        ),
        Err(Error::Bad)
    ));
}
