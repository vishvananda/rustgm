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
    total + env!("PA34_GRAPH_TAG").len() as u32
}
