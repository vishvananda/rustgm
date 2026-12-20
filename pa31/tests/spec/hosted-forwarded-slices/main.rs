fn joined<T: Copy>(rows: &[impl AsRef<[T]>]) -> Result<Vec<T>, ()> {
    Ok(rows[0].as_ref().to_vec())
}

fn count<T>(data: impl AsRef<[T]>) -> usize {
    data.as_ref().len()
}

fn via_borrow(data: &Vec<u8>) -> Result<usize, ()> {
    let copied = joined(&[data, data])?;
    assert_eq!(&copied, data);
    Ok(count(&&copied))
}

fn main() {
    let mut data = vec![3u8, 4, 5];
    let n = via_borrow(&data).unwrap();
    assert_eq!(n, count(&mut data));

    #[cfg(wrong)]
    let _ = count::<u16>(&data);

    println!("{n}");
}
