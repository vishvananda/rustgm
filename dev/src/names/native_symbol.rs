pub(super) fn lowir_token(name: &str) -> bool {
    name.bytes().all(|byte| {
        byte >= 0x80 || byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'.')
    })
}
