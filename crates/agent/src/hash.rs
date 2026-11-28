//! One 64-bit hash, shared by the journal, the file stamp and the document fingerprint.
//!
//! FNV-1a is enough here: these values are compared for equality within one machine, never used
//! as a security primitive. Three call sites had their own copy of the loop.

/// FNV-1a over `bytes`.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// FNV-1a as 16 lowercase hex digits, the form used in the journal and history file names.
pub fn fnv1a64_hex(bytes: &[u8]) -> String {
    format!("{:016x}", fnv1a64(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_stable_and_distinguishes_inputs() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64_hex(b""), "cbf29ce484222325");
        assert_ne!(fnv1a64(b"a"), fnv1a64(b"b"));
        assert_eq!(fnv1a64_hex(b"a").len(), 16);
    }
}
