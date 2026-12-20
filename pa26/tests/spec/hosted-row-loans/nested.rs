enum Item {
    Line(Line),
    Unused,
}
struct Line {
    chunks: Vec<Part>,
}
enum Part {
    Multiple(Vec<Part>),
    One(u8),
    Several(Vec<u8>),
    Gap,
}
fn update(items: &mut [Item]) -> u8 {
    fn gather<'a>(parts: &'a mut [Part], out: &mut Vec<&'a mut u8>) {
        for part in parts {
            match part {
                Part::Multiple(inner) => gather(inner, out),
                Part::One(n) => out.push(n),
                Part::Several(values) => {
                    for n in values {
                        out.push(n);
                    }
                }
                _ => {}
            }
        }
    }
    let mut saved = Vec::new();
    for item in items.iter_mut() {
        if let Item::Line(line) = item {
            gather(&mut line.chunks, &mut saved);
        }
    }
    if !saved.iter().any(|n| **n == 4) {
        return 0;
    }
    let mut sum = 0;
    for v in saved {
        *v += 1;
        sum += *v;
    }
    sum
}
fn main() {
    let mut items = [
        Item::Line(Line {
            chunks: vec![Part::One(2), Part::Gap],
        }),
        Item::Unused,
        Item::Line(Line {
            chunks: vec![Part::Multiple(vec![Part::Several(vec![4, 6])])],
        }),
    ];
    assert_eq!(update(&mut items), 15);
    assert_eq!(update(&mut items), 0);
}
