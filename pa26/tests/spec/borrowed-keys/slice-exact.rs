struct Table(u32, u32);

impl core::ops::Index<&[u8]> for Table {
    type Output = u32;
    fn index(&self, key: &[u8]) -> &u32 {
        if key[0] == 3 { &self.0 } else { &self.1 }
    }
}

// An exact implementation wins even though &[u8; 2] can also unsize.
impl core::ops::Index<&[u8; 2]> for Table {
    type Output = u32;
    fn index(&self, key: &[u8; 2]) -> &u32 {
        if key[0] == 3 { &self.1 } else { &self.0 }
    }
}

fn main() {
    let table = Table(3, 8);
    let read = |key: &[u8; 2]| table[key];
    let valid = read(&[3, 0]) == 8 && read(&[8, 0]) == 3;
    let _ = 1 / (valid as u32);
}
