//! Client-made identifiers: idempotency keys for posts, and claim tokens.

/// `n` random bytes from the OS.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    // The OS source never fails on supported platforms; fall back to time-derived bytes if it does.
    if getrandom::fill(&mut buf).is_err() {
        let mut x = crate::now_ms() as u64 ^ 0x9E37_79B9_7F4A_7C15;
        for b in buf.iter_mut() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = x as u8;
        }
    }
    buf
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char);
    }
    s
}

/// An idempotency key for a post: `tui.<32 hex>`. Safe for both backends' ID rules
/// (`^[A-Za-z0-9_.:-]{1,128}$` on Vercel's API; not a UUIDv8 or a `sync:` ID on the protocol).
pub fn post_id() -> String {
    format!("tui.{}", hex(&random_bytes::<16>()))
}

/// A claim token: 32 random bytes in base64url without padding (43 characters), which both the
/// protocol's `token` and Vercel's API `claimToken` take as they are.
pub fn claim_token() -> String {
    base64url(&random_bytes::<32>())
}

pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shapes() {
        let id = post_id();
        assert_eq!(id.len(), 4 + 32);
        assert!(id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'));
        let token = claim_token();
        assert_eq!(token.len(), 43);
        assert_ne!(claim_token(), token);
        assert_eq!(base64url(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64url(b"fo"), "Zm8");
    }
}
