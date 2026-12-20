struct Member<'a> {
    buf: Box<dyn AsRef<[u8]> + 'a>,
}
fn write<'a, W: std::io::Write>(w: &mut W, items: &'a [Member<'a>]) -> std::io::Result<()> {
    w.write_all((*items[0].buf).as_ref())
}
fn first<'a>(items: &'a [Member<'a>]) -> &'a [u8] {
    (*items[0].buf).as_ref()
}
fn main() {
    let data = vec![1, 2, 3];
    let member = Member {
        buf: Box::new(data),
    };
    let mut out = std::io::Cursor::new(Vec::new());
    write(&mut out, &[member]).expect("write");
    assert_eq!(out.into_inner(), [1, 2, 3]);
    #[cfg(escape)]
    {
        let late = Member {
            buf: Box::new(vec![4, 5]),
        };
        let borrowed = first(&[late]);
        assert_eq!(borrowed, [4, 5]);
    }
}
