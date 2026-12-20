use std::cell::Cell;

fn wrap(mut check: impl FnMut(&str) -> bool) -> impl FnMut(&str) -> bool {
    move |text| check(text)
}

fn main() {
    let visits = Cell::new(0);
    #[cfg(not(static_only))]
    let test = |s: &str| {
        visits.set(visits.get() + 1);
        s == "yes"
    };
    #[cfg(static_only)]
    let test = |s: &'static str| {
        visits.set(visits.get() + 1);
        s == "yes"
    };
    #[cfg(not(immutable))]
    let mut verify = wrap(test);
    #[cfg(immutable)]
    let verify = wrap(test);
    {
        let first = String::from("no");
        assert!(!verify(&first));
    }
    let second = String::from("yes");
    assert!(verify(&second));
    assert_eq!(visits.get(), 2);
    #[cfg(wrong_item)]
    verify(42);
}
