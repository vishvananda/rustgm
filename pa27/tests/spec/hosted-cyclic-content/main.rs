#[repr(u8)]
#[allow(dead_code)]
enum State {
    Active(u8),
    Inactive,
}

#[repr(C)]
struct Node {
    flag: u8,
    code: u32,
    state: State,
    flag_view: &'static bool,
    char_view: &'static char,
    variant_view: &'static bool,
}

static OWN: Node = Node {
    flag: if cfg!(reject_invalid_bool) { 2 } else { 1 },
    code: if cfg!(reject_invalid_char) {
        0xd800
    } else {
        0x1f980
    },
    #[cfg(not(reject_inactive))]
    state: State::Active(1),
    #[cfg(reject_inactive)]
    state: State::Inactive,
    flag_view: unsafe { &*(&raw const OWN.flag).cast::<bool>() },
    char_view: unsafe { &*(&raw const OWN.code).cast::<char>() },
    variant_view: unsafe { &*(&raw const OWN.state).cast::<u8>().add(1).cast::<bool>() },
};

// Force an actual typed load in each compile-only opposing case.
#[cfg(reject_invalid_bool)]
const _: bool = *OWN.flag_view;
#[cfg(reject_invalid_char)]
const _: char = *OWN.char_view;
#[cfg(reject_inactive)]
const _: bool = *OWN.variant_view;

#[repr(C)]
struct Peer {
    flag: u8,
    view: &'static bool,
}

static LEFT: Peer = Peer {
    flag: RIGHT.flag,
    view: unsafe { &*(&raw const RIGHT.flag).cast::<bool>() },
};

static RIGHT: Peer = Peer {
    flag: 1,
    view: unsafe { &*(&raw const LEFT.flag).cast::<bool>() },
};

fn main() {
    let same_flag = core::ptr::eq(OWN.flag_view as *const bool as *const u8, &OWN.flag);
    let same_char = core::ptr::eq(OWN.char_view as *const char as *const u32, &OWN.code);
    let same_peer = core::ptr::eq(RIGHT.view as *const bool as *const u8, &LEFT.flag);
    println!(
        "{} {} {} {} {} {} {} {}",
        *OWN.flag_view as u8,
        *OWN.char_view as u32,
        *OWN.variant_view as u8,
        *LEFT.view as u8,
        *RIGHT.view as u8,
        same_flag as u8,
        same_char as u8,
        same_peer as u8
    );
}
