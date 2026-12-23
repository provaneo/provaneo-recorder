//! ULIDs, because a receipt identifier has to sort by time and still be unguessable.
//!
//! Forty-eight bits of millisecond timestamp, eighty bits of randomness, Crockford
//! base32, twenty-six characters.

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

pub fn new(ms: u64) -> String {
    let mut entropy = [0u8; 10];
    getrandom::getrandom(&mut entropy).expect("the system has no randomness");
    encode(ms, &entropy)
}

pub fn encode(ms: u64, entropy: &[u8; 10]) -> String {
    let mut bytes = [0u8; 16];
    bytes[..6].copy_from_slice(&ms.to_be_bytes()[2..]);
    bytes[6..].copy_from_slice(entropy);

    let mut out = String::with_capacity(26);
    // 128 bits do not divide into 5-bit groups, so the first character carries three.
    let mut acc: u32 = 0;
    let mut bits = 0;
    out.push(ALPHABET[(bytes[0] >> 5) as usize] as char);
    acc = (acc << 3) | (bytes[0] & 0b1_1111) as u32;
    bits += 5;
    for byte in &bytes[1..] {
        acc = (acc << 8) | *byte as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 0b1_1111) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_and_sort_order() {
        let early = encode(1_798_025_597_482, &[0u8; 10]);
        let later = encode(1_798_025_597_483, &[0u8; 10]);
        assert_eq!(early.len(), 26);
        assert!(early < later, "{early} should sort before {later}");
        assert!(early.bytes().all(|b| ALPHABET.contains(&b)));
    }

    #[test]
    fn entropy_reaches_the_tail() {
        let a = encode(1_798_025_597_482, &[0u8; 10]);
        let b = encode(1_798_025_597_482, &[0xff; 10]);
        assert_ne!(a, b);
        assert_eq!(a[..10], b[..10]);
    }
}
