trait View<T: ?Sized> {
    fn view(&self) -> &T;
}
trait Wrap<T: ?Sized> {
    fn wrap(&self) -> Maybe<&T>;
}
trait Pick<T> {
    fn pick(&self) -> T;
}
enum Maybe<T> {
    Just(T),
    Nothing,
}
struct Flag(bool);
impl View<str> for Flag {
    fn view(&self) -> &str {
        if self.0 { "true" } else { "false" }
    }
}
impl View<[u8]> for Flag {
    fn view(&self) -> &[u8] {
        if self.0 { b"yes" } else { b"no" }
    }
}
impl View<[u8; 2]> for Flag {
    fn view(&self) -> &[u8; 2] {
        if self.0 { b"on" } else { b"of" }
    }
}
impl Wrap<str> for Flag {
    fn wrap(&self) -> Maybe<&str> {
        if self.0 { Maybe::Just("true") } else { Maybe::Nothing }
    }
}
impl Wrap<[u8]> for Flag {
    fn wrap(&self) -> Maybe<&[u8]> {
        Maybe::Nothing
    }
}
impl Pick<u8> for Flag {
    fn pick(&self) -> u8 {
        if self.0 { 1 } else { 0 }
    }
}
impl Pick<bool> for Flag {
    fn pick(&self) -> bool {
        self.0
    }
}
fn text(flag: &Flag) -> u8 {
    match flag.view() {
        "true" => 1,
        "false" => 2,
        _ => 3,
    }
}
fn bytes(flag: &Flag) -> u8 {
    match flag.view() {
        b"on" => 1,
        b"of" => 2,
        _ => 3,
    }
}
fn slice(flag: &Flag) -> u8 {
    match View::<[u8]>::view(flag) {
        b"yes" => 1,
        b"no" => 2,
        _ => 3,
    }
}
fn nested(flag: &Flag) -> u8 {
    match (flag.view(), flag.wrap()) {
        ("true", Maybe::Just("true")) => 1,
        (_, Maybe::Just(_)) => 3,
        (_, Maybe::Nothing) => 2,
    }
}
fn alternatives(flag: &Flag) -> u8 {
    if let "true" | "yes" = flag.view() { 1 } else { 2 }
}
fn bound(flag: &Flag) -> u8 {
    match flag.view() {
        text @ "true" => {
            let same: &str = text;
            match same {
                "true" => 1,
                _ => 3,
            }
        }
        _ => 2,
    }
}
fn referenced(flag: &Flag) -> u8 {
    match &flag.view() {
        &"true" => 1,
        _ => 2,
    }
}
fn integer(flag: &Flag) -> u8 {
    match flag.pick() {
        1 => 1,
        _ => 2,
    }
}
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    let on = Flag(true);
    let off = Flag(false);
    check(text(&on) == 1 && text(&off) == 2);
    check(bytes(&on) == 1 && bytes(&off) == 2);
    check(slice(&on) == 1 && slice(&off) == 2);
    check(nested(&on) == 1 && nested(&off) == 2);
    check(alternatives(&on) == 1 && alternatives(&off) == 2);
    check(bound(&on) == 1 && bound(&off) == 2);
    check(referenced(&on) == 1 && referenced(&off) == 2);
    check(integer(&on) == 1 && integer(&off) == 2);
}
