//! The number Unreal looks a package up by: CityHash64 of its name in lower case, as UTF-16.

const K0: u64 = 0xc3a5_c85c_97cb_3127;
const K1: u64 = 0xb492_b66f_be98_f273;
const K2: u64 = 0x9ae1_6a3b_2f90_404f;
const PAIR: u64 = 0x9ddf_ea08_eb38_2d69;

/// `/Game/…` for an asset of the game itself.
pub fn package_id(name: &str) -> u64 {
    let bytes: Vec<u8> = name.to_lowercase().encode_utf16().flat_map(u16::to_le_bytes).collect();
    city_hash(&bytes)
}

fn number<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    std::array::from_fn(|place| bytes[at + place])
}

fn long(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(number(bytes, at))
}

fn short(bytes: &[u8], at: usize) -> u64 {
    u32::from_le_bytes(number(bytes, at)).into()
}

const fn shift_mix(value: u64) -> u64 {
    value ^ (value >> 47)
}

const fn pair(low: u64, high: u64, factor: u64) -> u64 {
    let first = shift_mix((low ^ high).wrapping_mul(factor));
    shift_mix((high ^ first).wrapping_mul(factor)).wrapping_mul(factor)
}

const fn factor(length: usize) -> u64 {
    K2.wrapping_add(length as u64 * 2)
}

fn up_to_16(bytes: &[u8]) -> u64 {
    let length = bytes.len();
    match length {
        8.. => {
            let factor = factor(length);
            let a = long(bytes, 0).wrapping_add(K2);
            let b = long(bytes, length - 8);
            let c = b.rotate_right(37).wrapping_mul(factor).wrapping_add(a);
            let d = a.rotate_right(25).wrapping_add(b).wrapping_mul(factor);
            pair(c, d, factor)
        }
        4.. => pair((length as u64).wrapping_add(short(bytes, 0) << 3), short(bytes, length - 4), factor(length)),
        1.. => {
            let first = u64::from(bytes[0]) + (u64::from(bytes[length >> 1]) << 8);
            let last = length as u64 + (u64::from(bytes[length - 1]) << 2);
            shift_mix(first.wrapping_mul(K2) ^ last.wrapping_mul(K0)).wrapping_mul(K2)
        }
        0 => K2,
    }
}

fn up_to_32(bytes: &[u8]) -> u64 {
    let length = bytes.len();
    let factor = factor(length);
    let a = long(bytes, 0).wrapping_mul(K1);
    let b = long(bytes, 8);
    let c = long(bytes, length - 8).wrapping_mul(factor);
    let d = long(bytes, length - 16).wrapping_mul(K2);
    let low = a.wrapping_add(b).rotate_right(43).wrapping_add(c.rotate_right(30)).wrapping_add(d);
    pair(low, a.wrapping_add(b.wrapping_add(K2).rotate_right(18)).wrapping_add(c), factor)
}

fn up_to_64(bytes: &[u8]) -> u64 {
    let length = bytes.len();
    let factor = factor(length);
    let a = long(bytes, 0).wrapping_mul(K2);
    let b = long(bytes, 8);
    let c = long(bytes, length - 24);
    let d = long(bytes, length - 32);
    let e = long(bytes, 16).wrapping_mul(K2);
    let f = long(bytes, 24).wrapping_mul(9);
    let g = long(bytes, length - 8);
    let h = long(bytes, length - 16).wrapping_mul(factor);
    let sum = b.rotate_right(30).wrapping_add(c).wrapping_mul(9);
    let u = a.wrapping_add(g).rotate_right(43).wrapping_add(sum);
    let v = (a.wrapping_add(g) ^ d).wrapping_add(f).wrapping_add(1);
    let w = u.wrapping_add(v).wrapping_mul(factor).swap_bytes().wrapping_add(h);
    let x = e.wrapping_add(f).rotate_right(42).wrapping_add(c);
    let y = v.wrapping_add(w).wrapping_mul(factor).swap_bytes().wrapping_add(g).wrapping_mul(factor);
    let z = e.wrapping_add(f).wrapping_add(c);
    let a = x.wrapping_add(z).wrapping_mul(factor).wrapping_add(y).swap_bytes().wrapping_add(b);
    let b = shift_mix(z.wrapping_add(a).wrapping_mul(factor).wrapping_add(d).wrapping_add(h)).wrapping_mul(factor);
    b.wrapping_add(x)
}

/// 32 bytes at `at` mixed into two numbers.
fn weak(bytes: &[u8], at: usize, a: u64, b: u64) -> (u64, u64) {
    let [w, x, y, z] = [0, 8, 16, 24].map(|step| long(bytes, at + step));
    let first = a.wrapping_add(w);
    let mixed = b.wrapping_add(first).wrapping_add(z).rotate_right(21);
    let last = first.wrapping_add(x).wrapping_add(y);
    (last.wrapping_add(z), mixed.wrapping_add(last.rotate_right(44)).wrapping_add(first))
}

fn city_hash(bytes: &[u8]) -> u64 {
    let length = bytes.len();
    match length {
        ..=16 => return up_to_16(bytes),
        17..=32 => return up_to_32(bytes),
        33..=64 => return up_to_64(bytes),
        _ => {}
    }
    let mut x = long(bytes, length - 40);
    let mut y = long(bytes, length - 16).wrapping_add(long(bytes, length - 56));
    let mut z = pair(long(bytes, length - 48).wrapping_add(length as u64), long(bytes, length - 24), PAIR);
    let mut v = weak(bytes, length - 64, length as u64, z);
    let mut w = weak(bytes, length - 32, y.wrapping_add(K1), x);
    x = x.wrapping_mul(K1).wrapping_add(long(bytes, 0));
    for at in (0..(length - 1) & !63).step_by(64) {
        let next = |step: usize| long(bytes, at + step);
        x = x.wrapping_add(y).wrapping_add(v.0).wrapping_add(next(8)).rotate_right(37).wrapping_mul(K1);
        y = y.wrapping_add(v.1).wrapping_add(next(48)).rotate_right(42).wrapping_mul(K1);
        x ^= w.1;
        y = y.wrapping_add(v.0).wrapping_add(next(40));
        z = z.wrapping_add(w.0).rotate_right(33).wrapping_mul(K1);
        v = weak(bytes, at, v.1.wrapping_mul(K1), x.wrapping_add(w.0));
        w = weak(bytes, at + 32, z.wrapping_add(w.1), y.wrapping_add(next(16)));
        (z, x) = (x, z);
    }
    let low = pair(v.0, w.0, PAIR).wrapping_add(shift_mix(y).wrapping_mul(K1)).wrapping_add(z);
    pair(low, pair(v.1, w.1, PAIR).wrapping_add(x), PAIR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_every_length_give_the_number_the_engine_uses() {
        for (name, id) in [
            ("/a", 0xe8a5_55de_b9e6_123c),
            ("/Game/A", 0x4553_6791_432b_d5d0),
            ("/Game/BP_Box", 0x3efe_3888_2de1_7b5c),
            // These two are in the tables of the game.
            ("/Engine/BasicShapes/Cube", 0x24de_e4ab_3204_fe71),
            ("/Game/ArtRes/CharRes/Hero/Alf/Default/Role/Meshes/Combat/SK_AlfDefault_C_Body01", 0x1571_23ee_81bb_af1b),
        ] {
            assert_eq!(package_id(name), id, "{name}");
        }
    }
}
