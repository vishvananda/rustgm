struct Register {
    index: u16,
}
fn read(i: u16) -> Result<u16, ()> {
    Ok(i)
}
fn inspect(inputs: &[Register], out: &mut Vec<u16>) -> Option<Result<(), ()>> {
    Some((|| {
        let [target, player, source] = inputs else {
            return Err(());
        };
        out.push(read(target.index)? + read(source.index)? + read(player.index)?);
        Ok(())
    })())
}
fn main() {
    let inputs = [
        Register { index: 7 },
        Register { index: 11 },
        Register { index: 13 },
    ];
    let mut out = Vec::new();
    inspect(&inputs, &mut out).unwrap().unwrap();
    assert!(inspect(&[], &mut out).unwrap().is_err());
    assert_eq!(out, vec![31]);
}
