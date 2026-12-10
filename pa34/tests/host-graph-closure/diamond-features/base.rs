pub fn base_value() -> u32 {
    let mut total = 0u32;
    #[cfg(feature = "alpha")]
    {
        total += 10;
    }
    #[cfg(feature = "beta")]
    {
        total += 20;
    }
    #[cfg(host_profile)]
    {
        total += 5;
    }
    let tag_bonus = match env!("PA34_GRAPH_TAG") {
        "unified" => 7,
        _ => 0,
    };
    total + tag_bonus
}
