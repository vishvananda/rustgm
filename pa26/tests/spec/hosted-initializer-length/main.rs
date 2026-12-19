struct Choice {
    values: &'static [u8],
}

struct Menu {
    choices: &'static [Choice],
}

const fn choose(values: &'static [u8]) -> Choice {
    Choice { values }
}

const fn number(input: &str) -> u8 {
    let bytes = input.as_bytes();
    let mut position = 0;
    let mut result = 0;
    while position < bytes.len() {
        result = result * 10 + (bytes[position] - b'0');
        position += 1;
    }
    result
}

static MENU: Menu = Menu {
    choices: &[choose(&[number("20"), number("22")])],
};

pub fn read() -> u8 {
    let values = MENU.choices[0].values;
    values[0] + values[1]
}

const LENGTH: usize = "abcd".len();

struct Buffer([u8; LENGTH]);

fn main() {
    let buffer = Buffer([9, 10, 11, 12]);
    assert_eq!(buffer.0.len(), 4);
    println!("{}", read());
}
