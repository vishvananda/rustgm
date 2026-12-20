use std::ops::Deref;
use std::rc::Rc;

struct Fields {
    items: Rc<Vec<u8>>,
}

struct Record {
    fields: Fields,
    total: u8,
}

impl Deref for Record {
    type Target = Fields;

    fn deref(&self) -> &Self::Target {
        &self.fields
    }
}

fn update(record: &mut Record, index: Option<usize>) {
    #[cfg(escape)]
    {
        let _: Option<&'static u8> = index.and_then(|i| record.items.get(i));
    }
    if let Some(value) = index.and_then(|i| record.items.get(i)).map(|n| *n) {
        record.total += value;
    }
}

fn main() {
    let mut record = Record {
        fields: Fields {
            items: Rc::new(vec![40, 1, 2]),
        },
        total: 0,
    };
    update(&mut record, Some(0));
    update(&mut record, Some(2));
    update(&mut record, None);
    assert_eq!(record.total, 42);
}
