struct Stored<K, V> {
    key: K,
    value: V,
}

type Receipt = Stored<u8, u32>;

fn main() {
    let item = Stored { key: 3u8, value: 39u16 };
    let Receipt { value, .. } = item;
    let _ = value;
}
