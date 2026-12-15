struct Width(usize);

impl Width {
    const THREE: Self = Width(3);
}

const BYTES: [u8; Width::THREE.0] = [0; 3];

fn main() { let _ = BYTES; }
