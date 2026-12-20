#[derive(Clone, Copy)]
struct Card(u32);
#[derive(Debug)]
struct Missing;
struct Invalid;
impl From<Invalid> for Missing {
    fn from(_: Invalid) -> Self {
        Missing
    }
}

enum Command {
    One(Card),
    Many(Vec<Card>),
    Set { groups: Vec<Vec<Card>> },
}
enum Mapped {
    One(u32),
    Many(Vec<u32>),
    Set { groups: Vec<Vec<u32>> },
}
fn convert(values: &[u32], input: &Command) -> Result<Mapped, Missing> {
    let find = |id| values.iter().copied().find(|v| *v == id).ok_or(Missing);
    let object = |card: Card| find(card.0);
    Ok(match input {
        Command::One(card) => Mapped::One(object(*card)?),
        Command::Many(rows) => {
            Mapped::Many(rows.iter().copied().map(object).collect::<Result<_, _>>()?)
        }
        Command::Set { groups } => Mapped::Set {
            groups: groups
                .iter()
                .map(|group| group.iter().copied().map(object).collect())
                .collect::<Result<_, _>>()?,
        },
    })
}
fn main() {
    let input = Command::Set {
        groups: vec![vec![Card(12), Card(36)], vec![]],
    };
    assert!(
        matches!(convert(&[12,36], &input), Ok(Mapped::Set {groups}) if groups == [vec![12,36], vec![]])
    );
    assert!(convert(&[36], &input).is_err());
    assert!(matches!(
        convert(&[12], &Command::One(Card(12))),
        Ok(Mapped::One(12))
    ));
    assert!(
        matches!(convert(&[36], &Command::Many(vec![Card(36)])),Ok(Mapped::Many(v)) if v == [36])
    );
}
