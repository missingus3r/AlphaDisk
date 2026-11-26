//! Substring search in the lowercase form of a name, without building it: the name's stored bytes are compared
//! with ASCII capitals folded on the fly. That is exact for every name state, because the lowercase name is always
//! its source with ASCII lowercasing applied (`NAME_FOLD` names hold no other capitals; the others hold none).
//!
//! The scan looks for the needle's first and last byte 16 positions at a time with SSE2 (part of every x86_64),
//! each byte OR-ed with 0x20 when the needle has a letter there, and checks the whole needle only where both fit.
//! It reads up to 15 bytes past the name (other names in the arena, never matched); a name without that room at
//! the end of the arena, or another architecture, takes the plain loop.

/// A lowercase needle, prepared once per query term.
#[derive(Clone, Debug)]
pub(crate) struct Needle {
    bytes: Box<[u8]>,
    /// 0x20 when the needle's first (last) byte is a lowercase ASCII letter, which matches it in either case.
    first_mask: u8,
    last_mask: u8,
}

fn letter_mask(b: u8) -> u8 {
    if b.is_ascii_lowercase() {
        0x20
    } else {
        0
    }
}

impl Needle {
    /// `lower` comes lowercased (`to_lowercase`): an ASCII capital in it would match no name, as in a lowercase copy.
    pub(crate) fn new(lower: &str) -> Needle {
        Needle::from_bytes(lower.as_bytes())
    }

    pub(crate) fn from_bytes(b: &[u8]) -> Needle {
        let (first, last) = (b.first().copied().unwrap_or(0), b.last().copied().unwrap_or(0));
        Needle { bytes: b.into(), first_mask: letter_mask(first), last_mask: letter_mask(last) }
    }
}

/// `a`, ASCII-lowercased, is `b`.
#[inline]
pub(crate) fn eq_lowered(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_ascii_lowercase() == *y)
}

/// `hay[..len]` with ASCII capitals lowercased contains `n`. `hay` may go on past `len` (more bytes of the
/// arena): with 15 or more of them the SIMD scan runs.
#[inline]
pub(crate) fn contains(hay: &[u8], len: usize, n: &Needle) -> bool {
    let m = n.bytes.len();
    if m == 0 {
        return true;
    }
    if len < m {
        return false;
    }
    #[cfg(target_arch = "x86_64")]
    if hay.len() >= len + 15 {
        return contains_sse2(hay, len, n);
    }
    hay[..len].windows(m).any(|w| eq_lowered(w, &n.bytes))
}

/// Needs `1 <= n.len() <= len` and `hay.len() >= len + 15`.
#[cfg(target_arch = "x86_64")]
#[inline]
fn contains_sse2(hay: &[u8], len: usize, n: &Needle) -> bool {
    use std::arch::x86_64::*;
    let nb = &n.bytes[..];
    let last = nb.len() - 1;
    // Starts that leave room for the whole needle inside the name.
    let starts = len - last;
    let mut p = 0;
    while p < starts {
        // Both are 16 bytes: `p + last + 16 <= len + 15 <= hay.len()`.
        let a = &hay[p..p + 16];
        let b = &hay[p + last..p + last + 16];
        // SAFETY: SSE2 is part of the x86_64 baseline, and each load reads one of the 16-byte slices above
        // (`loadu` takes any alignment).
        let mut hits = unsafe {
            let fa = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(a.as_ptr().cast()), _mm_set1_epi8(n.first_mask as i8)), _mm_set1_epi8(nb[0] as i8));
            let fb = _mm_cmpeq_epi8(_mm_or_si128(_mm_loadu_si128(b.as_ptr().cast()), _mm_set1_epi8(n.last_mask as i8)), _mm_set1_epi8(nb[last] as i8));
            _mm_movemask_epi8(_mm_and_si128(fa, fb)) as u32
        };
        if starts - p < 16 {
            hits &= (1u32 << (starts - p)) - 1;
        }
        while hits != 0 {
            let q = p + hits.trailing_zeros() as usize;
            if eq_lowered(&hay[q..q + nb.len()], nb) {
                return true;
            }
            hits &= hits - 1;
        }
        p += 16;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The definition: `hay[..len]` ASCII-lowercased, as bytes, contains the needle.
    fn oracle(hay: &[u8], len: usize, needle: &[u8]) -> bool {
        let low = hay[..len].to_ascii_lowercase();
        needle.is_empty() || low.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn contains_matches_a_lowercased_copy() {
        // Letters in both cases, the bytes next to them that `| 0x20` would confuse ('@' '`' '[' '{'), digits,
        // punctuation and the bytes of 'ñ' / 'Ñ' (UTF-8 C3 B1 / C3 91).
        const ALPHA: &[u8] = b"aAbBzZ@`[{.1_ \xC3\xB1\x91";
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut rng = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut found = 0;
        for _ in 0..40_000 {
            let len = (rng() % 80) as usize;
            let mut hay: Vec<u8> = (0..len + 16).map(|_| ALPHA[(rng() % ALPHA.len() as u64) as usize]).collect();
            let m = 1 + (rng() % 5) as usize;
            let needle: Vec<u8> = if len >= m && rng() % 2 == 0 {
                // Often a piece of the name itself, so that there are matches to find.
                let at = (rng() % (len - m + 1) as u64) as usize;
                hay[at..at + m].to_ascii_lowercase()
            } else {
                (0..m).map(|_| ALPHA[(rng() % ALPHA.len() as u64) as usize].to_ascii_lowercase()).collect()
            };
            // The padding after the name repeats the needle: it is read, never matched.
            for (i, b) in hay[len..].iter_mut().enumerate() {
                *b = needle[i % m];
            }
            let n = Needle::from_bytes(&needle);
            let want = oracle(&hay, len, &needle);
            found += want as u32;
            assert_eq!(contains(&hay, len, &n), want, "padded: {:?} in {:?}", needle, &hay[..len]);
            assert_eq!(contains(&hay[..len], len, &n), want, "unpadded: {:?} in {:?}", needle, &hay[..len]);
        }
        assert!(found > 10_000, "{found} matches: the test must find things");
    }

    #[test]
    fn contains_edges() {
        let n = |s: &str| Needle::new(s);
        let pad = |s: &str| {
            let mut v = s.as_bytes().to_vec();
            v.extend_from_slice(&[b'x'; 16]);
            v
        };
        for (hay, needle, want) in [
            ("README.TXT", "readme", true),
            ("README.TXT", "txt", true),
            ("README.TXT", ".txt", true),
            ("README.TXT", "readme.txtx", false),
            ("Año.txt", "año", true),
            ("Año.txt", "ño", true),
            ("abc", "", true),
            ("", "a", false),
            ("ab", "abc", false),
            // Around the 16-byte steps of the SIMD scan.
            ("0123456789abcdeFOTO", "foto", true),
            ("0123456789abcdefFOTO", "foto", true),
            ("0123456789abcdefgFOTO", "foto", true),
            ("0123456789abcdefghijklmnopqrstuvwxyz0FoTo", "foto", true),
            ("0123456789abcdefghijklmnopqrstuvwxyz0Fot", "foto", false),
            ("@BC", "`bc", false),
            ("[x", "{x", false),
        ] {
            let len = hay.len();
            assert_eq!(contains(&pad(hay), len, &n(needle)), want, "padded {needle:?} in {hay:?}");
            assert_eq!(contains(hay.as_bytes(), len, &n(needle)), want, "{needle:?} in {hay:?}");
        }
        // Bytes past `len` never match, even when they complete the needle.
        assert!(!contains(b"xxxFOxxxxxxxxxxxxxxxxxxx", 4, &n("fo")));
        assert!(contains(b"xxFOxxxxxxxxxxxxxxxxxxxx", 4, &n("fo")));
        assert!(!contains(b"xxxFOTOxxxxxxxxxxxxxxxxxxxx", 5, &n("foto")));
        // A needle byte that is a capital (never from `parse`) matches nothing, like in a lowercase copy.
        assert!(!contains(b"FOTO", 4, &n("Foto")));
    }
}
