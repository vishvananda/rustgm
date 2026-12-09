use std::fmt::{self, Write};

struct Label<'a>(&'a str);

impl fmt::Display for Label<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.pad(self.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Node<'a> {
    name: &'a str,
    id: u16,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum State<T> {
    #[default]
    Idle,
    Work {
        payload: T,
    },
}

const fn checked(value: u8) -> u8 {
    assert!(value != 0, "source const assertion");
    match value {
        4 => value * 3,
        _ => panic!("source const panic"),
    }
}

#[cfg(reject_const_assertion)]
const FOLDED: u8 = checked(0);
#[cfg(reject_const_panic)]
const FOLDED: u8 = checked(9);
#[cfg(not(any(reject_const_assertion, reject_const_panic)))]
const FOLDED: u8 = checked(4);

fn main() -> fmt::Result {
    let args = format_args!("genuine literal");
    assert_eq!(args.as_str(), Some("genuine literal"));

    let work = State::Work {
        payload: Node {
            name: "borrowed",
            id: 7,
        },
    };
    let default = State::<Node<'_>>::default();
    let mut output = String::new();
    fmt::write(&mut output, args)?;
    write!(
        &mut output,
        "\n[{:->6.2}]|{:#018x}|{:#?}",
        Label("é🌿rest"),
        42u64,
        work
    )?;
    println!("{output}");
    println!(
        "{} {} {}",
        FOLDED,
        work.clone() == work,
        default == State::Idle
    );
    Ok(())
}
