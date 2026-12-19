struct Stored<K, V> {
    key: K,
    value: V,
}

type Receipt = Stored<u8, u32>;
type Reversed<A, B> = Stored<B, A>;

fn read(receipt: &Receipt) -> u32 {
    let Receipt { key, value } = receipt;
    *key as u32 + *value
}

fn reverse<A, B>(record: Stored<B, A>) -> A {
    let Reversed { value, .. } = record;
    value
}

fn main() {
    let item = Stored { key: 3u8, value: 39u32 };
    let _ = 1 / ((read(&item) == 42 && reverse(item) == 39) as u32);
}
