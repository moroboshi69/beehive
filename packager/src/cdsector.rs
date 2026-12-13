//! Building raw CD-ROM Mode 1 sectors from their 2048 bytes of user data: sync pattern,
//! header (address and mode), EDC and the P/Q ECC (ECMA-130 annex A and B).
//!
//! A disc pack can store a data track as user data only when rebuilding each sector
//! this way gives back exactly the bytes on the disc; the emulator then rebuilds them
//! the same way (Beetle PCE Fast's `encode_mode1_sector`).

/// Bytes in a raw sector.
pub const RAW: usize = 2352;
/// User data bytes in a Mode 1 sector.
pub const USER: usize = 2048;

const SYNC: [u8; 12] = [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0];

struct Tables {
    edc: [u32; 256],
    ecc_f: [u8; 256],
    ecc_b: [u8; 256],
}

fn tables() -> &'static Tables {
    static T: std::sync::OnceLock<Tables> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut t = Tables { edc: [0; 256], ecc_f: [0; 256], ecc_b: [0; 256] };
        for i in 0..256u32 {
            let j = (i << 1) ^ if i & 0x80 != 0 { 0x11D } else { 0 };
            t.ecc_f[i as usize] = j as u8;
            t.ecc_b[(i ^ j) as usize] = i as u8;
            let mut e = i;
            for _ in 0..8 {
                e = (e >> 1) ^ if e & 1 != 0 { 0xD801_8001 } else { 0 };
            }
            t.edc[i as usize] = e;
        }
        t
    })
}

fn bcd(v: u64) -> u8 {
    ((v / 10) << 4 | (v % 10)) as u8
}

/// One ECC block (P or Q) over the sector from its header on.
fn ecc_block(
    sector: &mut [u8; RAW],
    major_count: usize,
    minor_count: usize,
    major_mult: usize,
    minor_inc: usize,
    dest: usize,
) {
    let t = tables();
    let size = major_count * minor_count;
    for major in 0..major_count {
        let mut index = (major >> 1) * major_mult + (major & 1);
        let (mut a, mut b) = (0u8, 0u8);
        for _ in 0..minor_count {
            let v = sector[12 + index];
            index += minor_inc;
            if index >= size {
                index -= size;
            }
            a ^= v;
            b ^= v;
            a = t.ecc_f[a as usize];
        }
        a = t.ecc_b[(t.ecc_f[a as usize] ^ b) as usize];
        sector[dest + major] = a;
        sector[dest + major + major_count] = a ^ b;
    }
}

/// The raw Mode 1 sector at `lba` (sector 0 is 00:02:00) holding `user`.
pub fn mode1(lba: u64, user: &[u8]) -> [u8; RAW] {
    assert_eq!(user.len(), USER);
    let mut s = [0u8; RAW];
    s[..12].copy_from_slice(&SYNC);
    let a = lba + 150;
    s[12] = bcd(a / 4500);
    s[13] = bcd(a / 75 % 60);
    s[14] = bcd(a % 75);
    s[15] = 1;
    s[16..16 + USER].copy_from_slice(user);
    let t = tables();
    let edc = s[..2064].iter().fold(0u32, |e, &b| (e >> 8) ^ t.edc[((e ^ u32::from(b)) & 0xFF) as usize]);
    s[2064..2068].copy_from_slice(&edc.to_le_bytes());
    ecc_block(&mut s, 86, 24, 2, 86, 0x81C);
    ecc_block(&mut s, 52, 43, 86, 88, 0x8C8);
    s
}

/// Is `raw` exactly the Mode 1 sector that [`mode1`] builds for `lba` from its user data?
pub fn is_exact_mode1(lba: u64, raw: &[u8]) -> bool {
    raw.len() == RAW && raw[15] == 1 && mode1(lba, &raw[16..16 + USER])[..] == raw[..]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty (all-zero) Mode 1 sector at 00:47:65 as it is on a pressed CD: its
    /// EDC (4 bytes), 8 zero bytes and P/Q ECC (276 bytes).
    const EMPTY_AT_00_47_65: [&str; 6] = [
        "ca6bc6050000000000000000007a46f50000000000000000000000000000000000000000000000000000000000000000",
        "000000000000000000000000000000000000000000000000000000000000000000000000000043bd570f000000000000",
        "0000003d23f4000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
        "0000000000000000000000000000000000000000000000000000000089d6910a000000000000000000a5000000000000",
        "00000000000000000000000000000fc3f7eb2953d17b00000000000000000000000000000000a865547afcba00e20000",
        "000000000000000000000000000000000000c9c66a8ffbe458ad00000000000000000000000000000000ee9077f49986",
    ];

    #[test]
    fn rebuilds_a_real_empty_sector_exactly() {
        let lba = 47 * 75 + 65 - 150;
        let s = mode1(lba, &[0u8; USER]);
        assert_eq!(&s[..16], &[0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0x00, 0x47, 0x65, 1]);
        assert_eq!(hex::encode(&s[2064..]), EMPTY_AT_00_47_65.concat());
        assert!(is_exact_mode1(lba, &s));
        assert!(!is_exact_mode1(lba + 1, &s), "the address is part of the sector");
    }

    #[test]
    fn any_changed_byte_is_noticed() {
        let user: Vec<u8> = (0..USER).map(|i| (i * 31 % 251) as u8).collect();
        let s = mode1(1234, &user);
        assert!(is_exact_mode1(1234, &s));
        for at in [0, 13, 15, 100, 2064, 2070, 2100, 2351] {
            let mut bad = s;
            bad[at] ^= 1;
            assert!(!is_exact_mode1(1234, &bad), "byte {at}");
        }
    }
}
