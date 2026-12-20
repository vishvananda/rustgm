// Unused functions still need their cleanup plans checked. The two wide
// rows have many different partial moves. Between them a function needs
// many conditional drops at every return.
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {}
}

struct Row(
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
    Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard,
);

fn remove_first(index: u32, row: Row) -> u32 {
    match index {
        0 => { let _moved = row.0; return 1; }
        1 => { let _moved = row.1; return 2; }
        2 => { let _moved = row.0; return 3; }
        3 => { let _moved = row.1; return 4; }
        4 => { let _moved = row.0; return 5; }
        5 => { let _moved = row.1; return 6; }
        6 => { let _moved = row.0; return 7; }
        7 => { let _moved = row.1; return 8; }
        8 => { let _moved = row.0; return 9; }
        9 => { let _moved = row.1; return 10; }
        10 => { let _moved = row.0; return 11; }
        11 => { let _moved = row.1; return 12; }
        12 => { let _moved = row.0; return 13; }
        13 => { let _moved = row.1; return 14; }
        14 => { let _moved = row.0; return 15; }
        15 => { let _moved = row.1; return 16; }
        16 => { let _moved = row.0; return 17; }
        17 => { let _moved = row.1; return 18; }
        18 => { let _moved = row.0; return 19; }
        19 => { let _moved = row.1; return 20; }
        20 => { let _moved = row.0; return 21; }
        21 => { let _moved = row.1; return 22; }
        22 => { let _moved = row.0; return 23; }
        23 => { let _moved = row.1; return 24; }
        24 => { let _moved = row.0; return 25; }
        25 => { let _moved = row.1; return 26; }
        26 => { let _moved = row.0; return 27; }
        27 => { let _moved = row.1; return 28; }
        28 => { let _moved = row.0; return 29; }
        29 => { let _moved = row.1; return 30; }
        30 => { let _moved = row.0; return 31; }
        31 => { let _moved = row.1; return 32; }
        32 => { let _moved = row.0; return 33; }
        33 => { let _moved = row.1; return 34; }
        34 => { let _moved = row.0; return 35; }
        35 => { let _moved = row.1; return 36; }
        36 => { let _moved = row.0; return 37; }
        37 => { let _moved = row.1; return 38; }
        38 => { let _moved = row.0; return 39; }
        39 => { let _moved = row.1; return 40; }
        40 => { let _moved = row.0; return 41; }
        41 => { let _moved = row.1; return 42; }
        42 => { let _moved = row.0; return 43; }
        43 => { let _moved = row.1; return 44; }
        44 => { let _moved = row.0; return 45; }
        45 => { let _moved = row.1; return 46; }
        46 => { let _moved = row.0; return 47; }
        47 => { let _moved = row.1; return 48; }
        48 => { let _moved = row.0; return 49; }
        49 => { let _moved = row.1; return 50; }
        50 => { let _moved = row.0; return 51; }
        51 => { let _moved = row.1; return 52; }
        52 => { let _moved = row.0; return 53; }
        53 => { let _moved = row.1; return 54; }
        54 => { let _moved = row.0; return 55; }
        55 => { let _moved = row.1; return 56; }
        56 => { let _moved = row.0; return 57; }
        57 => { let _moved = row.1; return 58; }
        58 => { let _moved = row.0; return 59; }
        59 => { let _moved = row.1; return 60; }
        60 => { let _moved = row.0; return 61; }
        61 => { let _moved = row.1; return 62; }
        62 => { let _moved = row.0; return 63; }
        63 => { let _moved = row.1; return 64; }
        64 => { let _moved = row.0; return 65; }
        65 => { let _moved = row.1; return 66; }
        66 => { let _moved = row.0; return 67; }
        67 => { let _moved = row.1; return 68; }
        68 => { let _moved = row.0; return 69; }
        69 => { let _moved = row.1; return 70; }
        70 => { let _moved = row.0; return 71; }
        71 => { let _moved = row.1; return 72; }
        72 => { let _moved = row.0; return 73; }
        73 => { let _moved = row.1; return 74; }
        74 => { let _moved = row.0; return 75; }
        75 => { let _moved = row.1; return 76; }
        76 => { let _moved = row.0; return 77; }
        77 => { let _moved = row.1; return 78; }
        78 => { let _moved = row.0; return 79; }
        79 => { let _moved = row.1; return 80; }
        80 => { let _moved = row.0; return 81; }
        81 => { let _moved = row.1; return 82; }
        82 => { let _moved = row.0; return 83; }
        83 => { let _moved = row.1; return 84; }
        84 => { let _moved = row.0; return 85; }
        85 => { let _moved = row.1; return 86; }
        86 => { let _moved = row.0; return 87; }
        87 => { let _moved = row.1; return 88; }
        88 => { let _moved = row.0; return 89; }
        89 => { let _moved = row.1; return 90; }
        90 => { let _moved = row.0; return 91; }
        91 => { let _moved = row.1; return 92; }
        92 => { let _moved = row.0; return 93; }
        93 => { let _moved = row.1; return 94; }
        94 => { let _moved = row.0; return 95; }
        95 => { let _moved = row.1; return 96; }
        96 => { let _moved = row.0; return 97; }
        97 => { let _moved = row.1; return 98; }
        98 => { let _moved = row.0; return 99; }
        99 => { let _moved = row.1; return 100; }
        100 => { let _moved = row.0; return 101; }
        101 => { let _moved = row.1; return 102; }
        102 => { let _moved = row.0; return 103; }
        103 => { let _moved = row.1; return 104; }
        104 => { let _moved = row.0; return 105; }
        105 => { let _moved = row.1; return 106; }
        106 => { let _moved = row.0; return 107; }
        107 => { let _moved = row.1; return 108; }
        108 => { let _moved = row.0; return 109; }
        109 => { let _moved = row.1; return 110; }
        110 => { let _moved = row.0; return 111; }
        111 => { let _moved = row.1; return 112; }
        112 => { let _moved = row.0; return 113; }
        113 => { let _moved = row.1; return 114; }
        114 => { let _moved = row.0; return 115; }
        115 => { let _moved = row.1; return 116; }
        116 => { let _moved = row.0; return 117; }
        117 => { let _moved = row.1; return 118; }
        118 => { let _moved = row.0; return 119; }
        119 => { let _moved = row.1; return 120; }
        120 => { let _moved = row.0; return 121; }
        121 => { let _moved = row.1; return 122; }
        122 => { let _moved = row.0; return 123; }
        123 => { let _moved = row.1; return 124; }
        124 => { let _moved = row.0; return 125; }
        125 => { let _moved = row.1; return 126; }
        126 => { let _moved = row.0; return 127; }
        127 => { let _moved = row.1; return 128; }
        128 => { let _moved = row.0; return 129; }
        129 => { let _moved = row.1; return 130; }
        130 => { let _moved = row.0; return 131; }
        131 => { let _moved = row.1; return 132; }
        132 => { let _moved = row.0; return 133; }
        133 => { let _moved = row.1; return 134; }
        134 => { let _moved = row.0; return 135; }
        135 => { let _moved = row.1; return 136; }
        136 => { let _moved = row.0; return 137; }
        137 => { let _moved = row.1; return 138; }
        138 => { let _moved = row.0; return 139; }
        139 => { let _moved = row.1; return 140; }
        140 => { let _moved = row.0; return 141; }
        141 => { let _moved = row.1; return 142; }
        142 => { let _moved = row.0; return 143; }
        143 => { let _moved = row.1; return 144; }
        144 => { let _moved = row.0; return 145; }
        145 => { let _moved = row.1; return 146; }
        146 => { let _moved = row.0; return 147; }
        147 => { let _moved = row.1; return 148; }
        148 => { let _moved = row.0; return 149; }
        149 => { let _moved = row.1; return 150; }
        150 => { let _moved = row.0; return 151; }
        151 => { let _moved = row.1; return 152; }
        152 => { let _moved = row.0; return 153; }
        153 => { let _moved = row.1; return 154; }
        154 => { let _moved = row.0; return 155; }
        155 => { let _moved = row.1; return 156; }
        156 => { let _moved = row.0; return 157; }
        157 => { let _moved = row.1; return 158; }
        158 => { let _moved = row.0; return 159; }
        159 => { let _moved = row.1; return 160; }
        160 => { let _moved = row.0; return 161; }
        161 => { let _moved = row.1; return 162; }
        162 => { let _moved = row.0; return 163; }
        163 => { let _moved = row.1; return 164; }
        164 => { let _moved = row.0; return 165; }
        165 => { let _moved = row.1; return 166; }
        166 => { let _moved = row.0; return 167; }
        167 => { let _moved = row.1; return 168; }
        168 => { let _moved = row.0; return 169; }
        169 => { let _moved = row.1; return 170; }
        170 => { let _moved = row.0; return 171; }
        171 => { let _moved = row.1; return 172; }
        172 => { let _moved = row.0; return 173; }
        173 => { let _moved = row.1; return 174; }
        174 => { let _moved = row.0; return 175; }
        175 => { let _moved = row.1; return 176; }
        176 => { let _moved = row.0; return 177; }
        177 => { let _moved = row.1; return 178; }
        178 => { let _moved = row.0; return 179; }
        179 => { let _moved = row.1; return 180; }
        180 => { let _moved = row.0; return 181; }
        181 => { let _moved = row.1; return 182; }
        182 => { let _moved = row.0; return 183; }
        183 => { let _moved = row.1; return 184; }
        184 => { let _moved = row.0; return 185; }
        185 => { let _moved = row.1; return 186; }
        186 => { let _moved = row.0; return 187; }
        187 => { let _moved = row.1; return 188; }
        188 => { let _moved = row.0; return 189; }
        189 => { let _moved = row.1; return 190; }
        190 => { let _moved = row.0; return 191; }
        191 => { let _moved = row.1; return 192; }
        192 => { let _moved = row.0; return 193; }
        193 => { let _moved = row.1; return 194; }
        194 => { let _moved = row.0; return 195; }
        195 => { let _moved = row.1; return 196; }
        196 => { let _moved = row.0; return 197; }
        197 => { let _moved = row.1; return 198; }
        198 => { let _moved = row.0; return 199; }
        199 => { let _moved = row.1; return 200; }
        200 => { let _moved = row.0; return 201; }
        201 => { let _moved = row.1; return 202; }
        202 => { let _moved = row.0; return 203; }
        203 => { let _moved = row.1; return 204; }
        204 => { let _moved = row.0; return 205; }
        205 => { let _moved = row.1; return 206; }
        206 => { let _moved = row.0; return 207; }
        207 => { let _moved = row.1; return 208; }
        208 => { let _moved = row.0; return 209; }
        209 => { let _moved = row.1; return 210; }
        210 => { let _moved = row.0; return 211; }
        211 => { let _moved = row.1; return 212; }
        212 => { let _moved = row.0; return 213; }
        213 => { let _moved = row.1; return 214; }
        214 => { let _moved = row.0; return 215; }
        215 => { let _moved = row.1; return 216; }
        216 => { let _moved = row.0; return 217; }
        217 => { let _moved = row.1; return 218; }
        218 => { let _moved = row.0; return 219; }
        219 => { let _moved = row.1; return 220; }
        220 => { let _moved = row.0; return 221; }
        221 => { let _moved = row.1; return 222; }
        222 => { let _moved = row.0; return 223; }
        223 => { let _moved = row.1; return 224; }
        224 => { let _moved = row.0; return 225; }
        225 => { let _moved = row.1; return 226; }
        226 => { let _moved = row.0; return 227; }
        227 => { let _moved = row.1; return 228; }
        228 => { let _moved = row.0; return 229; }
        229 => { let _moved = row.1; return 230; }
        230 => { let _moved = row.0; return 231; }
        231 => { let _moved = row.1; return 232; }
        232 => { let _moved = row.0; return 233; }
        233 => { let _moved = row.1; return 234; }
        234 => { let _moved = row.0; return 235; }
        235 => { let _moved = row.1; return 236; }
        236 => { let _moved = row.0; return 237; }
        237 => { let _moved = row.1; return 238; }
        238 => { let _moved = row.0; return 239; }
        239 => { let _moved = row.1; return 240; }
        240 => { let _moved = row.0; return 241; }
        241 => { let _moved = row.1; return 242; }
        242 => { let _moved = row.0; return 243; }
        243 => { let _moved = row.1; return 244; }
        244 => { let _moved = row.0; return 245; }
        245 => { let _moved = row.1; return 246; }
        246 => { let _moved = row.0; return 247; }
        247 => { let _moved = row.1; return 248; }
        248 => { let _moved = row.0; return 249; }
        249 => { let _moved = row.1; return 250; }
        250 => { let _moved = row.0; return 251; }
        251 => { let _moved = row.1; return 252; }
        252 => { let _moved = row.0; return 253; }
        253 => { let _moved = row.1; return 254; }
        254 => { let _moved = row.0; return 255; }
        255 => { let _moved = row.1; return 256; }
        256 => { let _moved = row.0; return 257; }
        257 => { let _moved = row.1; return 258; }
        258 => { let _moved = row.0; return 259; }
        259 => { let _moved = row.1; return 260; }
        260 => { let _moved = row.0; return 261; }
        261 => { let _moved = row.1; return 262; }
        262 => { let _moved = row.0; return 263; }
        263 => { let _moved = row.1; return 264; }
        264 => { let _moved = row.0; return 265; }
        265 => { let _moved = row.1; return 266; }
        266 => { let _moved = row.0; return 267; }
        267 => { let _moved = row.1; return 268; }
        268 => { let _moved = row.0; return 269; }
        269 => { let _moved = row.1; return 270; }
        270 => { let _moved = row.0; return 271; }
        271 => { let _moved = row.1; return 272; }
        272 => { let _moved = row.0; return 273; }
        273 => { let _moved = row.1; return 274; }
        274 => { let _moved = row.0; return 275; }
        275 => { let _moved = row.1; return 276; }
        276 => { let _moved = row.0; return 277; }
        277 => { let _moved = row.1; return 278; }
        278 => { let _moved = row.0; return 279; }
        279 => { let _moved = row.1; return 280; }
        280 => { let _moved = row.0; return 281; }
        281 => { let _moved = row.1; return 282; }
        282 => { let _moved = row.0; return 283; }
        283 => { let _moved = row.1; return 284; }
        284 => { let _moved = row.0; return 285; }
        285 => { let _moved = row.1; return 286; }
        286 => { let _moved = row.0; return 287; }
        287 => { let _moved = row.1; return 288; }
        _ => 0,
    }
}

fn conditional(index: u32, take: bool) -> u32 {
    let (g0, g1, g2, g3, g4, g5, g6, g7) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g8, g9, g10, g11, g12, g13, g14, g15) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g16, g17, g18, g19, g20, g21, g22, g23) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g24, g25, g26, g27, g28, g29, g30, g31) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g32, g33, g34, g35, g36, g37, g38, g39) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g40, g41, g42, g43, g44, g45, g46, g47) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g48, g49, g50, g51, g52, g53, g54, g55) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g56, g57, g58, g59, g60, g61, g62, g63) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g64, g65, g66, g67, g68, g69, g70, g71) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g72, g73, g74, g75, g76, g77, g78, g79) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g80, g81, g82, g83, g84, g85, g86, g87) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g88, g89, g90, g91, g92, g93, g94, g95) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g96, g97, g98, g99, g100, g101, g102, g103) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g104, g105, g106, g107, g108, g109, g110, g111) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g112, g113, g114, g115, g116, g117, g118, g119) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g120, g121, g122, g123, g124, g125, g126, g127) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g128, g129, g130, g131, g132, g133, g134, g135) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g136, g137, g138, g139, g140, g141, g142, g143) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g144, g145, g146, g147, g148, g149, g150, g151) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g152, g153, g154, g155, g156, g157, g158, g159) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g160, g161, g162, g163, g164, g165, g166, g167) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g168, g169, g170, g171, g172, g173, g174, g175) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g176, g177, g178, g179, g180, g181, g182, g183) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g184, g185, g186, g187, g188, g189, g190, g191) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g192, g193, g194, g195, g196, g197, g198, g199) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g200, g201, g202, g203, g204, g205, g206, g207) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g208, g209, g210, g211, g212, g213, g214, g215) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g216, g217, g218, g219, g220, g221, g222, g223) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g224, g225, g226, g227, g228, g229, g230, g231) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g232, g233, g234, g235, g236, g237, g238, g239) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g240, g241, g242, g243, g244, g245, g246, g247) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g248, g249, g250, g251, g252, g253, g254, g255) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g256, g257, g258, g259, g260, g261, g262, g263) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g264, g265, g266, g267, g268, g269, g270, g271) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g272, g273, g274, g275, g276, g277, g278, g279) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g280, g281, g282, g283, g284, g285, g286, g287) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g288, g289, g290, g291, g292, g293, g294, g295) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g296, g297, g298, g299, g300, g301, g302, g303) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g304, g305, g306, g307, g308, g309, g310, g311) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g312, g313, g314, g315, g316, g317, g318, g319) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g320, g321, g322, g323, g324, g325, g326, g327) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g328, g329, g330, g331, g332, g333, g334, g335) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g336, g337, g338, g339, g340, g341, g342, g343) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g344, g345, g346, g347, g348, g349, g350, g351) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g352, g353, g354, g355, g356, g357, g358, g359) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    let (g360, g361, g362, g363, g364, g365, g366, g367) =
        (Guard, Guard, Guard, Guard, Guard, Guard, Guard, Guard);
    if take {
        let _moved = (g0, g1, g2, g3, g4, g5, g6, g7);
        let _moved = (g8, g9, g10, g11, g12, g13, g14, g15);
        let _moved = (g16, g17, g18, g19, g20, g21, g22, g23);
        let _moved = (g24, g25, g26, g27, g28, g29, g30, g31);
        let _moved = (g32, g33, g34, g35, g36, g37, g38, g39);
        let _moved = (g40, g41, g42, g43, g44, g45, g46, g47);
        let _moved = (g48, g49, g50, g51, g52, g53, g54, g55);
        let _moved = (g56, g57, g58, g59, g60, g61, g62, g63);
        let _moved = (g64, g65, g66, g67, g68, g69, g70, g71);
        let _moved = (g72, g73, g74, g75, g76, g77, g78, g79);
        let _moved = (g80, g81, g82, g83, g84, g85, g86, g87);
        let _moved = (g88, g89, g90, g91, g92, g93, g94, g95);
        let _moved = (g96, g97, g98, g99, g100, g101, g102, g103);
        let _moved = (g104, g105, g106, g107, g108, g109, g110, g111);
        let _moved = (g112, g113, g114, g115, g116, g117, g118, g119);
        let _moved = (g120, g121, g122, g123, g124, g125, g126, g127);
        let _moved = (g128, g129, g130, g131, g132, g133, g134, g135);
        let _moved = (g136, g137, g138, g139, g140, g141, g142, g143);
        let _moved = (g144, g145, g146, g147, g148, g149, g150, g151);
        let _moved = (g152, g153, g154, g155, g156, g157, g158, g159);
        let _moved = (g160, g161, g162, g163, g164, g165, g166, g167);
        let _moved = (g168, g169, g170, g171, g172, g173, g174, g175);
        let _moved = (g176, g177, g178, g179, g180, g181, g182, g183);
        let _moved = (g184, g185, g186, g187, g188, g189, g190, g191);
        let _moved = (g192, g193, g194, g195, g196, g197, g198, g199);
        let _moved = (g200, g201, g202, g203, g204, g205, g206, g207);
        let _moved = (g208, g209, g210, g211, g212, g213, g214, g215);
        let _moved = (g216, g217, g218, g219, g220, g221, g222, g223);
        let _moved = (g224, g225, g226, g227, g228, g229, g230, g231);
        let _moved = (g232, g233, g234, g235, g236, g237, g238, g239);
        let _moved = (g240, g241, g242, g243, g244, g245, g246, g247);
        let _moved = (g248, g249, g250, g251, g252, g253, g254, g255);
        let _moved = (g256, g257, g258, g259, g260, g261, g262, g263);
        let _moved = (g264, g265, g266, g267, g268, g269, g270, g271);
        let _moved = (g272, g273, g274, g275, g276, g277, g278, g279);
        let _moved = (g280, g281, g282, g283, g284, g285, g286, g287);
        let _moved = (g288, g289, g290, g291, g292, g293, g294, g295);
        let _moved = (g296, g297, g298, g299, g300, g301, g302, g303);
        let _moved = (g304, g305, g306, g307, g308, g309, g310, g311);
        let _moved = (g312, g313, g314, g315, g316, g317, g318, g319);
        let _moved = (g320, g321, g322, g323, g324, g325, g326, g327);
        let _moved = (g328, g329, g330, g331, g332, g333, g334, g335);
        let _moved = (g336, g337, g338, g339, g340, g341, g342, g343);
        let _moved = (g344, g345, g346, g347, g348, g349, g350, g351);
        let _moved = (g352, g353, g354, g355, g356, g357, g358, g359);
        let _moved = (g360, g361, g362, g363, g364, g365, g366, g367);
    }
    match index {
        0 => return 1, 1 => return 2, 2 => return 3, 3 => return 4,
        4 => return 5, 5 => return 6, 6 => return 7, 7 => return 8,
        8 => return 9, 9 => return 10, 10 => return 11, 11 => return 12,
        12 => return 13, 13 => return 14, 14 => return 15, 15 => return 16,
        16 => return 17, 17 => return 18, 18 => return 19, 19 => return 20,
        20 => return 21, 21 => return 22, 22 => return 23, 23 => return 24,
        24 => return 25, 25 => return 26, 26 => return 27, 27 => return 28,
        28 => return 29, 29 => return 30, 30 => return 31, 31 => return 32,
        32 => return 33, 33 => return 34, 34 => return 35, 35 => return 36,
        36 => return 37, 37 => return 38, 38 => return 39, 39 => return 40,
        40 => return 41, 41 => return 42, 42 => return 43, 43 => return 44,
        44 => return 45, 45 => return 46, 46 => return 47, 47 => return 48,
        48 => return 49, 49 => return 50, 50 => return 51, 51 => return 52,
        52 => return 53, 53 => return 54, 54 => return 55, 55 => return 56,
        56 => return 57, 57 => return 58, 58 => return 59, 59 => return 60,
        60 => return 61, 61 => return 62, 62 => return 63, 63 => return 64,
        64 => return 65, 65 => return 66, 66 => return 67, 67 => return 68,
        68 => return 69, 69 => return 70, 70 => return 71, 71 => return 72,
        72 => return 73, 73 => return 74, 74 => return 75, 75 => return 76,
        76 => return 77, 77 => return 78, 78 => return 79, 79 => return 80,
        80 => return 81, 81 => return 82, 82 => return 83, 83 => return 84,
        84 => return 85, 85 => return 86, 86 => return 87, 87 => return 88,
        88 => return 89, 89 => return 90, 90 => return 91, 91 => return 92,
        92 => return 93, 93 => return 94, 94 => return 95, 95 => return 96,
        96 => return 97, 97 => return 98, 98 => return 99, 99 => return 100,
        100 => return 101, 101 => return 102, 102 => return 103, 103 => return 104,
        104 => return 105, 105 => return 106, 106 => return 107, 107 => return 108,
        108 => return 109, 109 => return 110, 110 => return 111, 111 => return 112,
        112 => return 113, 113 => return 114, 114 => return 115, 115 => return 116,
        116 => return 117, 117 => return 118, 118 => return 119, 119 => return 120,
        120 => return 121, 121 => return 122, 122 => return 123, 123 => return 124,
        124 => return 125, 125 => return 126, 126 => return 127, 127 => return 128,
        128 => return 129, 129 => return 130, 130 => return 131, 131 => return 132,
        132 => return 133, 133 => return 134, 134 => return 135, 135 => return 136,
        136 => return 137, 137 => return 138, 138 => return 139, 139 => return 140,
        140 => return 141, 141 => return 142, 142 => return 143, 143 => return 144,
        144 => return 145, 145 => return 146, 146 => return 147, 147 => return 148,
        148 => return 149, 149 => return 150, 150 => return 151, 151 => return 152,
        152 => return 153, 153 => return 154, 154 => return 155, 155 => return 156,
        156 => return 157, 157 => return 158, 158 => return 159, 159 => return 160,
        160 => return 161, 161 => return 162, 162 => return 163, 163 => return 164,
        164 => return 165, 165 => return 166, 166 => return 167, 167 => return 168,
        168 => return 169, 169 => return 170, 170 => return 171, 171 => return 172,
        172 => return 173, 173 => return 174, 174 => return 175, 175 => return 176,
        176 => return 177, 177 => return 178, 178 => return 179, 179 => return 180,
        180 => return 181, 181 => return 182, 182 => return 183, 183 => return 184,
        184 => return 185, 185 => return 186, 186 => return 187, 187 => return 188,
        188 => return 189, 189 => return 190, 190 => return 191, 191 => return 192,
        192 => return 193, 193 => return 194, 194 => return 195, 195 => return 196,
        196 => return 197, 197 => return 198, 198 => return 199, 199 => return 200,
        200 => return 201, 201 => return 202, 202 => return 203, 203 => return 204,
        204 => return 205, 205 => return 206, 206 => return 207, 207 => return 208,
        208 => return 209, 209 => return 210, 210 => return 211, 211 => return 212,
        212 => return 213, 213 => return 214, 214 => return 215, 215 => return 216,
        216 => return 217, 217 => return 218, 218 => return 219, 219 => return 220,
        220 => return 221, 221 => return 222, 222 => return 223, 223 => return 224,
        224 => return 225, 225 => return 226, 226 => return 227, 227 => return 228,
        228 => return 229, 229 => return 230, 230 => return 231, 231 => return 232,
        232 => return 233, 233 => return 234, 234 => return 235, 235 => return 236,
        236 => return 237, 237 => return 238, 238 => return 239, 239 => return 240,
        240 => return 241, 241 => return 242, 242 => return 243, 243 => return 244,
        244 => return 245, 245 => return 246, 246 => return 247, 247 => return 248,
        248 => return 249, 249 => return 250, 250 => return 251, 251 => return 252,
        252 => return 253, 253 => return 254, 254 => return 255, 255 => return 256,
        256 => return 257, 257 => return 258, 258 => return 259, 259 => return 260,
        260 => return 261, 261 => return 262, 262 => return 263, 263 => return 264,
        264 => return 265, 265 => return 266, 266 => return 267, 267 => return 268,
        268 => return 269, 269 => return 270, 270 => return 271, 271 => return 272,
        272 => return 273, 273 => return 274, 274 => return 275, 275 => return 276,
        276 => return 277, 277 => return 278, 278 => return 279, 279 => return 280,
        280 => return 281, 281 => return 282, 282 => return 283, 283 => return 284,
        284 => return 285, 285 => return 286, 286 => return 287, 287 => return 288,
        288 => return 289, 289 => return 290, 290 => return 291, 291 => return 292,
        292 => return 293, 293 => return 294, 294 => return 295, 295 => return 296,
        296 => return 297, 297 => return 298, 298 => return 299, 299 => return 300,
        300 => return 301, 301 => return 302, 302 => return 303, 303 => return 304,
        304 => return 305, 305 => return 306, 306 => return 307, 307 => return 308,
        308 => return 309, 309 => return 310, 310 => return 311, 311 => return 312,
        312 => return 313, 313 => return 314, 314 => return 315, 315 => return 316,
        316 => return 317, 317 => return 318, 318 => return 319, 319 => return 320,
        320 => return 321, 321 => return 322, 322 => return 323, 323 => return 324,
        324 => return 325, 325 => return 326, 326 => return 327, 327 => return 328,
        328 => return 329, 329 => return 330, 330 => return 331, 331 => return 332,
        332 => return 333, 333 => return 334, 334 => return 335, 335 => return 336,
        336 => return 337, 337 => return 338, 338 => return 339, 339 => return 340,
        340 => return 341, 341 => return 342, 342 => return 343, 343 => return 344,
        344 => return 345, 345 => return 346, 346 => return 347, 347 => return 348,
        348 => return 349, 349 => return 350, 350 => return 351, 351 => return 352,
        352 => return 353, 353 => return 354, 354 => return 355, 355 => return 356,
        356 => return 357, 357 => return 358, 358 => return 359, 359 => return 360,
        360 => return 361, 361 => return 362, 362 => return 363, 363 => return 364,
        364 => return 365, 365 => return 366, 366 => return 367, 367 => return 368,
        368 => return 369, 369 => return 370, 370 => return 371, 371 => return 372,
        372 => return 373, 373 => return 374, 374 => return 375, 375 => return 376,
        376 => return 377, 377 => return 378, 378 => return 379, 379 => return 380,
        380 => return 381, 381 => return 382, 382 => return 383, 383 => return 384,
        384 => return 385, 385 => return 386, 386 => return 387, 387 => return 388,
        388 => return 389, 389 => return 390, 390 => return 391, 391 => return 392,
        392 => return 393, 393 => return 394, 394 => return 395, 395 => return 396,
        396 => return 397, 397 => return 398, 398 => return 399, 399 => return 400,
        400 => return 401, 401 => return 402, 402 => return 403, 403 => return 404,
        404 => return 405, 405 => return 406, 406 => return 407, 407 => return 408,
        408 => return 409, 409 => return 410, 410 => return 411, 411 => return 412,
        412 => return 413, 413 => return 414, 414 => return 415, 415 => return 416,
        416 => return 417, 417 => return 418, 418 => return 419, 419 => return 420,
        420 => return 421, 421 => return 422, 422 => return 423, 423 => return 424,
        424 => return 425, 425 => return 426, 426 => return 427, 427 => return 428,
        428 => return 429, 429 => return 430, 430 => return 431, 431 => return 432,
        432 => return 433, 433 => return 434, 434 => return 435, 435 => return 436,
        436 => return 437, 437 => return 438, 438 => return 439, 439 => return 440,
        440 => return 441, 441 => return 442, 442 => return 443, 443 => return 444,
        444 => return 445, 445 => return 446, 446 => return 447, 447 => return 448,
        448 => return 449, 449 => return 450, 450 => return 451, 451 => return 452,
        452 => return 453, 453 => return 454, 454 => return 455, 455 => return 456,
        456 => return 457, 457 => return 458, 458 => return 459, 459 => return 460,
        460 => return 461, 461 => return 462, 462 => return 463, 463 => return 464,
        464 => return 465, 465 => return 466, 466 => return 467, 467 => return 468,
        468 => return 469, 469 => return 470, 470 => return 471, 471 => return 472,
        472 => return 473, 473 => return 474, 474 => return 475, 475 => return 476,
        476 => return 477, 477 => return 478, 478 => return 479, 479 => return 480,
        480 => return 481, 481 => return 482, 482 => return 483, 483 => return 484,
        484 => return 485, 485 => return 486, 486 => return 487, 487 => return 488,
        488 => return 489, 489 => return 490, 490 => return 491, 491 => return 492,
        492 => return 493, 493 => return 494, 494 => return 495, 495 => return 496,
        496 => return 497, 497 => return 498, 498 => return 499, 499 => return 500,
        500 => return 501, 501 => return 502, 502 => return 503, 503 => return 504,
        504 => return 505, 505 => return 506, 506 => return 507, 507 => return 508,
        508 => return 509, 509 => return 510, 510 => return 511, 511 => return 512,
        512 => return 513, 513 => return 514, 514 => return 515, 515 => return 516,
        516 => return 517, 517 => return 518, 518 => return 519, 519 => return 520,
        520 => return 521, 521 => return 522, 522 => return 523, 523 => return 524,
        524 => return 525, 525 => return 526, 526 => return 527, 527 => return 528,
        528 => return 529, 529 => return 530, 530 => return 531, 531 => return 532,
        532 => return 533, 533 => return 534, 534 => return 535, 535 => return 536,
        536 => return 537, 537 => return 538, 538 => return 539, 539 => return 540,
        540 => return 541, 541 => return 542, 542 => return 543, 543 => return 544,
        544 => return 545, 545 => return 546, 546 => return 547, 547 => return 548,
        548 => return 549, 549 => return 550, 550 => return 551, 551 => return 552,
        552 => return 553, 553 => return 554, 554 => return 555, 555 => return 556,
        556 => return 557, 557 => return 558, 558 => return 559, 559 => return 560,
        560 => return 561, 561 => return 562, 562 => return 563, 563 => return 564,
        564 => return 565, 565 => return 566, 566 => return 567, 567 => return 568,
        568 => return 569, 569 => return 570, 570 => return 571, 571 => return 572,
        572 => return 573, 573 => return 574, 574 => return 575, 575 => return 576,
        576 => return 577, 577 => return 578, 578 => return 579, 579 => return 580,
        580 => return 581, 581 => return 582, 582 => return 583, 583 => return 584,
        584 => return 585, 585 => return 586, 586 => return 587, 587 => return 588,
        588 => return 589, 589 => return 590, 590 => return 591, 591 => return 592,
        592 => return 593, 593 => return 594, 594 => return 595, 595 => return 596,
        596 => return 597, 597 => return 598, 598 => return 599, 599 => return 600,
        600 => return 601, 601 => return 602, 602 => return 603, 603 => return 604,
        604 => return 605, 605 => return 606, 606 => return 607, 607 => return 608,
        608 => return 609, 609 => return 610, 610 => return 611, 611 => return 612,
        612 => return 613, 613 => return 614, 614 => return 615, 615 => return 616,
        616 => return 617, 617 => return 618, 618 => return 619, 619 => return 620,
        620 => return 621, 621 => return 622, 622 => return 623, 623 => return 624,
        624 => return 625, 625 => return 626, 626 => return 627, 627 => return 628,
        628 => return 629, 629 => return 630, 630 => return 631, 631 => return 632,
        632 => return 633, 633 => return 634, 634 => return 635, 635 => return 636,
        636 => return 637, 637 => return 638, 638 => return 639, 639 => return 640,
        640 => return 641, 641 => return 642, 642 => return 643, 643 => return 644,
        644 => return 645, 645 => return 646, 646 => return 647, 647 => return 648,
        648 => return 649, 649 => return 650, 650 => return 651, 651 => return 652,
        652 => return 653, 653 => return 654, 654 => return 655, 655 => return 656,
        656 => return 657, 657 => return 658, 658 => return 659, 659 => return 660,
        660 => return 661, 661 => return 662, 662 => return 663, 663 => return 664,
        664 => return 665, 665 => return 666, 666 => return 667, 667 => return 668,
        668 => return 669, 669 => return 670, 670 => return 671, 671 => return 672,
        672 => return 673, 673 => return 674, 674 => return 675, 675 => return 676,
        676 => return 677, 677 => return 678, 678 => return 679, 679 => return 680,
        680 => return 681, 681 => return 682, 682 => return 683, 683 => return 684,
        684 => return 685, 685 => return 686, 686 => return 687, 687 => return 688,
        688 => return 689, 689 => return 690, 690 => return 691, 691 => return 692,
        692 => return 693, 693 => return 694, 694 => return 695, 695 => return 696,
        696 => return 697, 697 => return 698, 698 => return 699, 699 => return 700,
        700 => return 701, 701 => return 702, 702 => return 703, 703 => return 704,
        704 => return 705, 705 => return 706, 706 => return 707, 707 => return 708,
        708 => return 709, 709 => return 710, 710 => return 711, 711 => return 712,
        712 => return 713, 713 => return 714, 714 => return 715, 715 => return 716,
        716 => return 717, 717 => return 718, 718 => return 719, 719 => return 720,
        720 => return 721, 721 => return 722, 722 => return 723, 723 => return 724,
        724 => return 725, 725 => return 726, 726 => return 727, 727 => return 728,
        728 => return 729, 729 => return 730, 730 => return 731, 731 => return 732,
        732 => return 733, 733 => return 734, 734 => return 735, 735 => return 736,
        _ => 0,
    }
}

fn remove_last(index: u32, row: Row) -> u32 {
    match index {
        0 => { let _moved = row.959; return 1; }
        1 => { let _moved = row.958; return 2; }
        2 => { let _moved = row.959; return 3; }
        3 => { let _moved = row.958; return 4; }
        4 => { let _moved = row.959; return 5; }
        5 => { let _moved = row.958; return 6; }
        6 => { let _moved = row.959; return 7; }
        7 => { let _moved = row.958; return 8; }
        8 => { let _moved = row.959; return 9; }
        9 => { let _moved = row.958; return 10; }
        10 => { let _moved = row.959; return 11; }
        11 => { let _moved = row.958; return 12; }
        12 => { let _moved = row.959; return 13; }
        13 => { let _moved = row.958; return 14; }
        14 => { let _moved = row.959; return 15; }
        15 => { let _moved = row.958; return 16; }
        16 => { let _moved = row.959; return 17; }
        17 => { let _moved = row.958; return 18; }
        18 => { let _moved = row.959; return 19; }
        19 => { let _moved = row.958; return 20; }
        20 => { let _moved = row.959; return 21; }
        21 => { let _moved = row.958; return 22; }
        22 => { let _moved = row.959; return 23; }
        23 => { let _moved = row.958; return 24; }
        24 => { let _moved = row.959; return 25; }
        25 => { let _moved = row.958; return 26; }
        26 => { let _moved = row.959; return 27; }
        27 => { let _moved = row.958; return 28; }
        28 => { let _moved = row.959; return 29; }
        29 => { let _moved = row.958; return 30; }
        30 => { let _moved = row.959; return 31; }
        31 => { let _moved = row.958; return 32; }
        32 => { let _moved = row.959; return 33; }
        33 => { let _moved = row.958; return 34; }
        34 => { let _moved = row.959; return 35; }
        35 => { let _moved = row.958; return 36; }
        36 => { let _moved = row.959; return 37; }
        37 => { let _moved = row.958; return 38; }
        38 => { let _moved = row.959; return 39; }
        39 => { let _moved = row.958; return 40; }
        40 => { let _moved = row.959; return 41; }
        41 => { let _moved = row.958; return 42; }
        42 => { let _moved = row.959; return 43; }
        43 => { let _moved = row.958; return 44; }
        44 => { let _moved = row.959; return 45; }
        45 => { let _moved = row.958; return 46; }
        46 => { let _moved = row.959; return 47; }
        47 => { let _moved = row.958; return 48; }
        48 => { let _moved = row.959; return 49; }
        49 => { let _moved = row.958; return 50; }
        50 => { let _moved = row.959; return 51; }
        51 => { let _moved = row.958; return 52; }
        52 => { let _moved = row.959; return 53; }
        53 => { let _moved = row.958; return 54; }
        54 => { let _moved = row.959; return 55; }
        55 => { let _moved = row.958; return 56; }
        56 => { let _moved = row.959; return 57; }
        57 => { let _moved = row.958; return 58; }
        58 => { let _moved = row.959; return 59; }
        59 => { let _moved = row.958; return 60; }
        60 => { let _moved = row.959; return 61; }
        61 => { let _moved = row.958; return 62; }
        62 => { let _moved = row.959; return 63; }
        63 => { let _moved = row.958; return 64; }
        64 => { let _moved = row.959; return 65; }
        65 => { let _moved = row.958; return 66; }
        66 => { let _moved = row.959; return 67; }
        67 => { let _moved = row.958; return 68; }
        68 => { let _moved = row.959; return 69; }
        69 => { let _moved = row.958; return 70; }
        70 => { let _moved = row.959; return 71; }
        71 => { let _moved = row.958; return 72; }
        72 => { let _moved = row.959; return 73; }
        73 => { let _moved = row.958; return 74; }
        74 => { let _moved = row.959; return 75; }
        75 => { let _moved = row.958; return 76; }
        76 => { let _moved = row.959; return 77; }
        77 => { let _moved = row.958; return 78; }
        78 => { let _moved = row.959; return 79; }
        79 => { let _moved = row.958; return 80; }
        80 => { let _moved = row.959; return 81; }
        81 => { let _moved = row.958; return 82; }
        82 => { let _moved = row.959; return 83; }
        83 => { let _moved = row.958; return 84; }
        84 => { let _moved = row.959; return 85; }
        85 => { let _moved = row.958; return 86; }
        86 => { let _moved = row.959; return 87; }
        87 => { let _moved = row.958; return 88; }
        88 => { let _moved = row.959; return 89; }
        89 => { let _moved = row.958; return 90; }
        90 => { let _moved = row.959; return 91; }
        91 => { let _moved = row.958; return 92; }
        92 => { let _moved = row.959; return 93; }
        93 => { let _moved = row.958; return 94; }
        94 => { let _moved = row.959; return 95; }
        95 => { let _moved = row.958; return 96; }
        96 => { let _moved = row.959; return 97; }
        97 => { let _moved = row.958; return 98; }
        98 => { let _moved = row.959; return 99; }
        99 => { let _moved = row.958; return 100; }
        100 => { let _moved = row.959; return 101; }
        101 => { let _moved = row.958; return 102; }
        102 => { let _moved = row.959; return 103; }
        103 => { let _moved = row.958; return 104; }
        104 => { let _moved = row.959; return 105; }
        105 => { let _moved = row.958; return 106; }
        106 => { let _moved = row.959; return 107; }
        107 => { let _moved = row.958; return 108; }
        108 => { let _moved = row.959; return 109; }
        109 => { let _moved = row.958; return 110; }
        110 => { let _moved = row.959; return 111; }
        111 => { let _moved = row.958; return 112; }
        112 => { let _moved = row.959; return 113; }
        113 => { let _moved = row.958; return 114; }
        114 => { let _moved = row.959; return 115; }
        115 => { let _moved = row.958; return 116; }
        116 => { let _moved = row.959; return 117; }
        117 => { let _moved = row.958; return 118; }
        118 => { let _moved = row.959; return 119; }
        119 => { let _moved = row.958; return 120; }
        120 => { let _moved = row.959; return 121; }
        121 => { let _moved = row.958; return 122; }
        122 => { let _moved = row.959; return 123; }
        123 => { let _moved = row.958; return 124; }
        124 => { let _moved = row.959; return 125; }
        125 => { let _moved = row.958; return 126; }
        126 => { let _moved = row.959; return 127; }
        127 => { let _moved = row.958; return 128; }
        128 => { let _moved = row.959; return 129; }
        129 => { let _moved = row.958; return 130; }
        130 => { let _moved = row.959; return 131; }
        131 => { let _moved = row.958; return 132; }
        132 => { let _moved = row.959; return 133; }
        133 => { let _moved = row.958; return 134; }
        134 => { let _moved = row.959; return 135; }
        135 => { let _moved = row.958; return 136; }
        136 => { let _moved = row.959; return 137; }
        137 => { let _moved = row.958; return 138; }
        138 => { let _moved = row.959; return 139; }
        139 => { let _moved = row.958; return 140; }
        140 => { let _moved = row.959; return 141; }
        141 => { let _moved = row.958; return 142; }
        142 => { let _moved = row.959; return 143; }
        143 => { let _moved = row.958; return 144; }
        144 => { let _moved = row.959; return 145; }
        145 => { let _moved = row.958; return 146; }
        146 => { let _moved = row.959; return 147; }
        147 => { let _moved = row.958; return 148; }
        148 => { let _moved = row.959; return 149; }
        149 => { let _moved = row.958; return 150; }
        150 => { let _moved = row.959; return 151; }
        151 => { let _moved = row.958; return 152; }
        152 => { let _moved = row.959; return 153; }
        153 => { let _moved = row.958; return 154; }
        154 => { let _moved = row.959; return 155; }
        155 => { let _moved = row.958; return 156; }
        156 => { let _moved = row.959; return 157; }
        157 => { let _moved = row.958; return 158; }
        158 => { let _moved = row.959; return 159; }
        159 => { let _moved = row.958; return 160; }
        160 => { let _moved = row.959; return 161; }
        161 => { let _moved = row.958; return 162; }
        162 => { let _moved = row.959; return 163; }
        163 => { let _moved = row.958; return 164; }
        164 => { let _moved = row.959; return 165; }
        165 => { let _moved = row.958; return 166; }
        166 => { let _moved = row.959; return 167; }
        167 => { let _moved = row.958; return 168; }
        168 => { let _moved = row.959; return 169; }
        169 => { let _moved = row.958; return 170; }
        170 => { let _moved = row.959; return 171; }
        171 => { let _moved = row.958; return 172; }
        172 => { let _moved = row.959; return 173; }
        173 => { let _moved = row.958; return 174; }
        174 => { let _moved = row.959; return 175; }
        175 => { let _moved = row.958; return 176; }
        176 => { let _moved = row.959; return 177; }
        177 => { let _moved = row.958; return 178; }
        178 => { let _moved = row.959; return 179; }
        179 => { let _moved = row.958; return 180; }
        180 => { let _moved = row.959; return 181; }
        181 => { let _moved = row.958; return 182; }
        182 => { let _moved = row.959; return 183; }
        183 => { let _moved = row.958; return 184; }
        184 => { let _moved = row.959; return 185; }
        185 => { let _moved = row.958; return 186; }
        186 => { let _moved = row.959; return 187; }
        187 => { let _moved = row.958; return 188; }
        188 => { let _moved = row.959; return 189; }
        189 => { let _moved = row.958; return 190; }
        190 => { let _moved = row.959; return 191; }
        191 => { let _moved = row.958; return 192; }
        192 => { let _moved = row.959; return 193; }
        193 => { let _moved = row.958; return 194; }
        194 => { let _moved = row.959; return 195; }
        195 => { let _moved = row.958; return 196; }
        196 => { let _moved = row.959; return 197; }
        197 => { let _moved = row.958; return 198; }
        198 => { let _moved = row.959; return 199; }
        199 => { let _moved = row.958; return 200; }
        200 => { let _moved = row.959; return 201; }
        201 => { let _moved = row.958; return 202; }
        202 => { let _moved = row.959; return 203; }
        203 => { let _moved = row.958; return 204; }
        204 => { let _moved = row.959; return 205; }
        205 => { let _moved = row.958; return 206; }
        206 => { let _moved = row.959; return 207; }
        207 => { let _moved = row.958; return 208; }
        208 => { let _moved = row.959; return 209; }
        209 => { let _moved = row.958; return 210; }
        210 => { let _moved = row.959; return 211; }
        211 => { let _moved = row.958; return 212; }
        212 => { let _moved = row.959; return 213; }
        213 => { let _moved = row.958; return 214; }
        214 => { let _moved = row.959; return 215; }
        215 => { let _moved = row.958; return 216; }
        216 => { let _moved = row.959; return 217; }
        217 => { let _moved = row.958; return 218; }
        218 => { let _moved = row.959; return 219; }
        219 => { let _moved = row.958; return 220; }
        220 => { let _moved = row.959; return 221; }
        221 => { let _moved = row.958; return 222; }
        222 => { let _moved = row.959; return 223; }
        223 => { let _moved = row.958; return 224; }
        224 => { let _moved = row.959; return 225; }
        225 => { let _moved = row.958; return 226; }
        226 => { let _moved = row.959; return 227; }
        227 => { let _moved = row.958; return 228; }
        228 => { let _moved = row.959; return 229; }
        229 => { let _moved = row.958; return 230; }
        230 => { let _moved = row.959; return 231; }
        231 => { let _moved = row.958; return 232; }
        232 => { let _moved = row.959; return 233; }
        233 => { let _moved = row.958; return 234; }
        234 => { let _moved = row.959; return 235; }
        235 => { let _moved = row.958; return 236; }
        236 => { let _moved = row.959; return 237; }
        237 => { let _moved = row.958; return 238; }
        238 => { let _moved = row.959; return 239; }
        239 => { let _moved = row.958; return 240; }
        240 => { let _moved = row.959; return 241; }
        241 => { let _moved = row.958; return 242; }
        242 => { let _moved = row.959; return 243; }
        243 => { let _moved = row.958; return 244; }
        244 => { let _moved = row.959; return 245; }
        245 => { let _moved = row.958; return 246; }
        246 => { let _moved = row.959; return 247; }
        247 => { let _moved = row.958; return 248; }
        248 => { let _moved = row.959; return 249; }
        249 => { let _moved = row.958; return 250; }
        250 => { let _moved = row.959; return 251; }
        251 => { let _moved = row.958; return 252; }
        252 => { let _moved = row.959; return 253; }
        253 => { let _moved = row.958; return 254; }
        254 => { let _moved = row.959; return 255; }
        255 => { let _moved = row.958; return 256; }
        256 => { let _moved = row.959; return 257; }
        257 => { let _moved = row.958; return 258; }
        258 => { let _moved = row.959; return 259; }
        259 => { let _moved = row.958; return 260; }
        260 => { let _moved = row.959; return 261; }
        261 => { let _moved = row.958; return 262; }
        262 => { let _moved = row.959; return 263; }
        263 => { let _moved = row.958; return 264; }
        264 => { let _moved = row.959; return 265; }
        265 => { let _moved = row.958; return 266; }
        266 => { let _moved = row.959; return 267; }
        267 => { let _moved = row.958; return 268; }
        268 => { let _moved = row.959; return 269; }
        269 => { let _moved = row.958; return 270; }
        270 => { let _moved = row.959; return 271; }
        271 => { let _moved = row.958; return 272; }
        272 => { let _moved = row.959; return 273; }
        273 => { let _moved = row.958; return 274; }
        274 => { let _moved = row.959; return 275; }
        275 => { let _moved = row.958; return 276; }
        276 => { let _moved = row.959; return 277; }
        277 => { let _moved = row.958; return 278; }
        278 => { let _moved = row.959; return 279; }
        279 => { let _moved = row.958; return 280; }
        280 => { let _moved = row.959; return 281; }
        281 => { let _moved = row.958; return 282; }
        282 => { let _moved = row.959; return 283; }
        283 => { let _moved = row.958; return 284; }
        284 => { let _moved = row.959; return 285; }
        285 => { let _moved = row.958; return 286; }
        286 => { let _moved = row.959; return 287; }
        287 => { let _moved = row.958; return 288; }
        _ => 0,
    }
}

fn main() {}
