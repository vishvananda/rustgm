pub(crate) fn gnu_init_array_section(name: &str) -> bool {
    if name == ".init_array" {
        return true;
    }
    let Some(priority) = name.strip_prefix(".init_array.") else {
        return false;
    };
    !priority.is_empty()
        && priority.bytes().all(|byte| byte.is_ascii_digit())
        && priority.parse::<u16>().is_ok()
}
