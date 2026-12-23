pub fn base_tag() -> u32 {
    #[cfg(feature = "pa45_enabled")]
    let bonus = 10u32;
    #[cfg(not(feature = "pa45_enabled"))]
    let bonus = 0u32;
    let tag_len = match env!("PA45_ROUNDTRIP_TAG") {
        "roundtrip" => 9,
        _ => 0,
    };
    bonus + tag_len
}
