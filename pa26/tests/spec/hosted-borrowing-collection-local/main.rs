struct Page {
    contents: Contents,
}

enum Contents {
    Draft { names: Vec<String> },
    Published { names: Vec<String> },
    Missing,
}

fn extract(values: &[Page]) -> impl Iterator<Item = &str> {
    values.iter().flat_map(|page| match &page.contents {
        Contents::Draft { names } | Contents::Published { names } => {
            let other = vec![String::from("lost")];
            other.iter().map(String::as_str).collect()
        }
        Contents::Missing => Vec::new(),
    })
}

fn main() {
    let data = [
        Page {
            contents: Contents::Draft {
                names: vec![String::from("a")],
            },
        },
        Page {
            contents: Contents::Published {
                names: vec![String::from("b")],
            },
        },
        Page {
            contents: Contents::Missing,
        },
    ];
    assert_eq!(extract(&data).count(), 2);
}
