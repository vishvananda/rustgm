mod broken;

pub fn total() -> u32 {
    broken::value() + 1
}
