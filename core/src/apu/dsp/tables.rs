//! S-DSP lookup tables.
//!
//! Provenance: the envelope rates are from Anomie's S-DSP documentation
//! (COUNTERS section). The Gaussian table is stored as a literal, generated
//! once from the supplied construction. The construction is kept below as a
//! test-only reference. ASSUMPTION until checked against a second source;
//! see RUST-NOTES.md.

/// Envelope counter rates, indexed by the 5-bit rate field. Entry 0 means
/// "never". ASSUMPTION: the meaning of each entry (one envelope event every
/// 30720 / entry samples, per the supplied comment) is checked by the
/// envelope tests in A4a3.
pub const ENVELOPE_RATE_TABLE: [u16; 32] = [
    0x0000, 0x000F, 0x0014, 0x0018, 0x001E, 0x0028, 0x0030, 0x003C, 0x0050, 0x0060, 0x0078, 0x00A0,
    0x00C0, 0x00F0, 0x0140, 0x0180, 0x01E0, 0x0280, 0x0300, 0x03C0, 0x0500, 0x0600, 0x0780, 0x0A00,
    0x0C00, 0x0F00, 0x1400, 0x1800, 0x1E00, 0x2800, 0x3C00, 0x7800,
];

/// Gaussian interpolation table: 512 entries, 11-bit, read as signed.
/// Generated once from `gaussian_construct_table` (test-only reference), so
/// the emulator does not depend on the platform's `sin` and `cos`.
pub const GAUSS: [i16; 512] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2,
    2, 2, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10,
    10, 11, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 15, 16, 16, 17, 17, 18, 19, 19, 20, 20, 21, 21,
    22, 23, 23, 24, 24, 25, 26, 27, 27, 28, 29, 29, 30, 31, 32, 32, 33, 34, 35, 36, 36, 37, 38, 39,
    40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 58, 59, 60, 61, 62, 64, 65,
    66, 67, 69, 70, 71, 73, 74, 76, 77, 78, 80, 81, 83, 84, 86, 87, 89, 90, 92, 94, 95, 97, 99,
    100, 102, 104, 106, 107, 109, 111, 113, 115, 117, 118, 120, 122, 124, 126, 128, 130, 132, 134,
    137, 139, 141, 143, 145, 147, 150, 152, 154, 156, 159, 161, 163, 166, 168, 171, 173, 175, 178,
    180, 183, 186, 188, 191, 193, 196, 199, 201, 204, 207, 210, 212, 215, 218, 221, 224, 227, 230,
    233, 236, 239, 242, 245, 248, 251, 254, 257, 260, 263, 267, 270, 273, 276, 280, 283, 286, 290,
    293, 297, 300, 304, 307, 311, 314, 318, 321, 325, 328, 332, 336, 339, 343, 347, 351, 354, 358,
    362, 366, 370, 374, 378, 381, 385, 389, 393, 397, 401, 405, 410, 414, 418, 422, 426, 430, 434,
    439, 443, 447, 451, 456, 460, 464, 469, 473, 477, 482, 486, 491, 495, 499, 504, 508, 513, 517,
    522, 527, 531, 536, 540, 545, 550, 554, 559, 563, 568, 573, 577, 582, 587, 592, 596, 601, 606,
    611, 615, 620, 625, 630, 635, 640, 644, 649, 654, 659, 664, 669, 674, 678, 683, 688, 693, 698,
    703, 708, 713, 718, 723, 728, 732, 737, 742, 747, 752, 757, 762, 767, 772, 777, 782, 787, 792,
    797, 802, 806, 811, 816, 821, 826, 831, 836, 841, 846, 851, 855, 860, 865, 870, 875, 880, 884,
    889, 894, 899, 904, 908, 913, 918, 923, 927, 932, 937, 941, 946, 951, 955, 960, 965, 969, 974,
    978, 983, 988, 992, 997, 1001, 1005, 1010, 1014, 1019, 1023, 1027, 1032, 1036, 1040, 1045,
    1049, 1053, 1057, 1061, 1066, 1070, 1074, 1078, 1082, 1086, 1090, 1094, 1098, 1102, 1106, 1109,
    1113, 1117, 1121, 1125, 1128, 1132, 1136, 1139, 1143, 1146, 1150, 1153, 1157, 1160, 1164, 1167,
    1170, 1174, 1177, 1180, 1183, 1186, 1190, 1193, 1196, 1199, 1202, 1205, 1207, 1210, 1213, 1216,
    1219, 1221, 1224, 1227, 1229, 1232, 1234, 1237, 1239, 1241, 1244, 1246, 1248, 1251, 1253, 1255,
    1257, 1259, 1261, 1263, 1265, 1267, 1269, 1270, 1272, 1274, 1275, 1277, 1279, 1280, 1282, 1283,
    1284, 1286, 1287, 1288, 1290, 1291, 1292, 1293, 1294, 1295, 1296, 1297, 1297, 1298, 1299, 1300,
    1300, 1301, 1302, 1302, 1303, 1303, 1303, 1304, 1304, 1304, 1304, 1304, 1305, 1305,
];

/// Test-only reference: the supplied construction that produced `GAUSS`.
/// The emulator never calls this at runtime.
#[cfg(test)]
pub fn gaussian_construct_table() -> [i16; 512] {
    use std::f64::consts::PI;

    let mut raw = [0.0f64; 512];
    let mut gauss = [0i16; 512];
    for n in 0..512usize {
        let k = 0.5 + n as f64;
        let s = (PI * k * 1.280 / 1024.0).sin();
        let t = ((PI * k * 2.000 / 1023.0).cos() - 1.0) * 0.50;
        let u = ((PI * k * 4.000 / 1023.0).cos() - 1.0) * 0.08;
        raw[511 - n] = s * (t + u + 1.0) / k;
    }
    for phase in 0..128usize {
        let taps = [phase, phase + 256, 511 - phase, 255 - phase];
        let sum: f64 = taps.iter().map(|&i| raw[i]).sum();
        let scale = 2048.0 / sum;
        for &i in &taps {
            gauss[i] = (raw[i] * scale + 0.5) as i16;
        }
    }
    gauss
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_rates_start_at_zero_and_never_decrease() {
        assert_eq!(ENVELOPE_RATE_TABLE[0], 0);
        assert!(ENVELOPE_RATE_TABLE[1..].windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(ENVELOPE_RATE_TABLE[31], 0x7800);
    }

    #[test]
    fn gaussian_taps_sum_to_2048_within_rounding_for_every_phase() {
        for phase in 0..128usize {
            let taps = [phase, phase + 256, 511 - phase, 255 - phase];
            let sum: i32 = taps.iter().map(|&i| i32::from(GAUSS[i])).sum();
            assert!((sum - 2048).abs() <= 2, "phase {phase}: sum {sum}");
        }
    }

    #[test]
    fn gaussian_centre_tap_is_positive() {
        assert!(GAUSS[256] > 0);
    }

    #[test]
    fn gaussian_published_taps_match() {
        assert_eq!(GAUSS[0], 0);
        assert_eq!(GAUSS[128], 58);
        assert_eq!(GAUSS[511], 1305);
    }

    #[test]
    fn gaussian_literal_matches_its_construction() {
        assert_eq!(GAUSS, gaussian_construct_table());
    }
}
