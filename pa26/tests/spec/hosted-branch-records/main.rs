type Data = [u8; 32768];

struct Packet {
    tag: u32,
    data: Data,
}

fn choose(key: u32, input: Data) -> Result<Packet, ()> {
    match key {
        0 => Ok(Packet {
            tag: 0,
            data: input,
        }),
        1 => Ok(Packet {
            tag: 2,
            data: input,
        }),
        2 => Ok(Packet {
            tag: 4,
            data: input,
        }),
        3 => Ok(Packet {
            tag: 6,
            data: input,
        }),
        4 => Ok(Packet {
            tag: 8,
            data: input,
        }),
        5 => Ok(Packet {
            tag: 10,
            data: input,
        }),
        6 => Ok(Packet {
            tag: 12,
            data: input,
        }),
        7 => Ok(Packet {
            tag: 14,
            data: input,
        }),
        8 => Ok(Packet {
            tag: 16,
            data: input,
        }),
        9 => Ok(Packet {
            tag: 18,
            data: input,
        }),
        10 => Ok(Packet {
            tag: 20,
            data: input,
        }),
        11 => Ok(Packet {
            tag: 22,
            data: input,
        }),
        12 => Ok(Packet {
            tag: 24,
            data: input,
        }),
        13 => Ok(Packet {
            tag: 26,
            data: input,
        }),
        14 => Ok(Packet {
            tag: 28,
            data: input,
        }),
        15 => Ok(Packet {
            tag: 30,
            data: input,
        }),
        16 => Ok(Packet {
            tag: 32,
            data: input,
        }),
        17 => Ok(Packet {
            tag: 34,
            data: input,
        }),
        18 => Ok(Packet {
            tag: 36,
            data: input,
        }),
        19 => Ok(Packet {
            tag: 38,
            data: input,
        }),
        20 => Ok(Packet {
            tag: 40,
            data: input,
        }),
        21 => Ok(Packet {
            tag: 42,
            data: input,
        }),
        22 => Ok(Packet {
            tag: 44,
            data: input,
        }),
        23 => Ok(Packet {
            tag: 46,
            data: input,
        }),
        _ => Err(()),
    }
}

fn verify() {
    recurse();
    let mut input = [3u8; 32768];
    for i in [0u32, 4, 23] {
        input[4] = i as u8;
        let value = choose(i, input).unwrap();
        assert_eq!(value.tag, 2 * i);
        assert_eq!(value.data[4], i as u8);
        assert_eq!(value.data[32767], 3);
    }
    assert!(choose(24, input).is_err());
}

fn leaf(byte: u8) -> [u8; 1024] {
    [byte; 1024]
}

fn parse(level: usize, digit: u8) -> Result<[u8; 1024], ()> {
    if level == 0 {
        return match digit {
            0 => Ok(leaf(11)),
            1 => Ok(leaf(12)),
            2 => Ok(leaf(13)),
            3 => Ok(leaf(14)),
            4 => Ok(leaf(15)),
            5 => Ok(leaf(16)),
            6 => Ok(leaf(17)),
            7 => Ok(leaf(18)),
            8 => Ok(leaf(19)),
            9 => Ok(leaf(20)),
            _ => Err(()),
        };
    }
    let mut packet = parse(level - 1, digit)?;
    packet[level] = (level as u8) ^ packet[0];
    Ok(packet)
}

fn recurse() {
    for digit in [0, 4, 9] {
        let packet = parse(96, digit).unwrap();
        assert_eq!(packet[1023], digit + 11);
        assert_eq!(packet[0], digit + 11);
        assert_eq!(packet[96], (digit + 11) ^ 96);
    }
    assert!(parse(96, 10).is_err());
}

fn main() {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(verify)
        .unwrap()
        .join()
        .unwrap();
}
