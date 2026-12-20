pub struct Sheet<'a> {
    pub pairs: &'a [(&'a u8, u32)],
    pub columns: &'a [&'a u8],
}

pub struct Book<'a> {
    pub sheet: &'a Sheet<'a>,
}

pub const BOOKS: &[Book<'_>] = &[Book {
    sheet: &Sheet {
        pairs: &[(&1, 2), (&3, 4)],
        columns: &[&5, &6],
    },
}];
