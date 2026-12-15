trait State {
    type Fields;
}
struct Hold<'a, T: 'a>(&'a (), T);

fn keep<'a, H: State + 'a>(t: &'a (), fields: H::Fields) {
    let _: Hold<'a, H::Fields> = Hold(t, fields);
}

#[cfg(reverse)]
fn reverse<'a, H: State>(t: &'a (), h: H)
where
    H::Fields: 'a,
{
    let _: Hold<'a, H> = Hold(t, h);
}

#[cfg(extra)]
trait Borrow<'b> {
    type Fields;
}
#[cfg(extra)]
fn extra<'a, 'b, H: Borrow<'b> + 'a>(t: &'a (), f: H::Fields) {
    let _: Hold<'a, H::Fields> = Hold(t, f);
}
