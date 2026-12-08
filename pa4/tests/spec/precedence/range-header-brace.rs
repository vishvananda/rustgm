{
    for value in 2u8.. {
        if value == 4 {
            break;
        }
    }
    for _ in (2u8..{ 4u8 }) {}
    if let _ = .. {}
    let _ = ..{ 4u8 };
}
