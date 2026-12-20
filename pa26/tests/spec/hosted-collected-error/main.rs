#[derive(Debug)]
enum Failure<K> {
    Invalid,
    Foreign(K),
}

struct Record<K> {
    key: K,
    value: u8,
}

fn decode<K>(input: Vec<(K, Option<u8>)>) -> Result<Vec<Record<K>>, Failure<K>> {
    let rows = input
        .into_iter()
        .map(|(key, item)| {
            Ok(Record {
                key,
                #[cfg(not(wrong_error))]
                value: item.ok_or(Failure::Invalid)?,
                #[cfg(wrong_error)]
                value: item.ok_or(Failure::<u32>::Invalid)?,
            })
        })
        .collect::<Result<Vec<_>, Failure<K>>>()?;
    Ok(rows)
}

fn main() {
    assert!(matches!(decode(vec![("x", None)]), Err(Failure::Invalid)));
    let rows = decode(vec![(3, Some(99))]).unwrap();
    assert!(matches!(rows.as_slice(), [Record { key: 3, value: 99 }]));
    let _ = Failure::Foreign(0);
}
