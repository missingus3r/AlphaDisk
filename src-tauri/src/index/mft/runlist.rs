//! NTFS mapping pairs (data runs) of a non-resident attribute.
use super::MftError;

/// A run of clusters; `lcn` is `None` for a sparse (unallocated) run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    pub lcn: Option<u64>,
    pub clusters: u64,
}

/// Decodes mapping pairs up to their `0x00` terminator.
///
/// Each run is a header byte (low nibble: size of the length field, high nibble: size of the offset field,
/// both little endian), the cluster count, then the LCN as a signed delta from the previous run's LCN.
/// No offset field means a sparse run, which leaves the running LCN alone.
pub fn decode_runlist(bytes: &[u8]) -> Result<Vec<Extent>, MftError> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut lcn: i64 = 0;
    let mut total: u64 = 0;
    loop {
        let head = *bytes.get(pos).ok_or(MftError::BadRunlist)?;
        if head == 0 {
            return Ok(out);
        }
        let (len_size, off_size) = ((head & 0x0F) as usize, (head >> 4) as usize);
        if len_size == 0 || len_size > 8 || off_size > 8 {
            return Err(MftError::BadRunlist);
        }
        let fields = bytes.get(pos + 1..pos + 1 + len_size + off_size).ok_or(MftError::BadRunlist)?;
        let (len_bytes, off_bytes) = fields.split_at(len_size);
        // VCNs are signed 64-bit: neither a run nor the whole attribute can pass 2^63 clusters.
        let clusters = le_unsigned(len_bytes);
        total = total.checked_add(clusters).ok_or(MftError::BadRunlist)?;
        if clusters == 0 || total > i64::MAX as u64 {
            return Err(MftError::BadRunlist);
        }
        let run_lcn = if off_bytes.is_empty() {
            None
        } else {
            lcn = lcn.checked_add(le_signed(off_bytes)).filter(|&l| l >= 0).ok_or(MftError::BadRunlist)?;
            Some(lcn as u64)
        };
        out.push(Extent { lcn: run_lcn, clusters });
        pos += 1 + len_size + off_size;
    }
}

/// 1 to 8 little-endian bytes, zero-extended.
fn le_unsigned(b: &[u8]) -> u64 {
    let mut a = [0u8; 8];
    a[..b.len()].copy_from_slice(b);
    u64::from_le_bytes(a)
}

/// 1 to 8 little-endian bytes, sign-extended from the top byte.
fn le_signed(b: &[u8]) -> i64 {
    let fill = if b.last().is_some_and(|&x| x & 0x80 != 0) { 0xFF } else { 0x00 };
    let mut a = [fill; 8];
    a[..b.len()].copy_from_slice(b);
    i64::from_le_bytes(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ext(lcn: Option<u64>, clusters: u64) -> Extent {
        Extent { lcn, clusters }
    }

    #[test]
    fn runlist_decodes_relative_offsets() {
        let r = decode_runlist(&[0x21, 0x18, 0x34, 0x56, 0x11, 0x30, 0x60, 0x01, 0x10, 0x00]).unwrap();
        assert_eq!(r, vec![ext(Some(22068), 24), ext(Some(22164), 48), ext(None, 16)]);
    }

    #[test]
    fn runlist_negative_offset() {
        let r = decode_runlist(&[0x21, 0x10, 0x00, 0x01, 0x11, 0x08, 0xF0, 0x00]).unwrap();
        assert_eq!(r, vec![ext(Some(256), 16), ext(Some(240), 8)]);
    }

    #[test]
    fn runlist_wide_fields_and_empty() {
        assert_eq!(decode_runlist(&[0x00]).unwrap(), vec![]);
        // Bytes after the terminator are ignored.
        assert_eq!(decode_runlist(&[0x00, 0xFF, 0xFF]).unwrap(), vec![]);
        // 8-byte length and offset; a sparse run keeps the running LCN.
        let mut b = vec![0x88];
        b.extend_from_slice(&0x0000_0001_0000_0000u64.to_le_bytes());
        b.extend_from_slice(&0x0000_0040_0000_0000u64.to_le_bytes());
        b.extend_from_slice(&[0x01, 0x05, 0x31, 0x02, 0xFF, 0xFF, 0xFF, 0x00]);
        assert_eq!(
            decode_runlist(&b).unwrap(),
            vec![ext(Some(0x40_0000_0000), 1 << 32), ext(None, 5), ext(Some(0x40_0000_0000 - 1), 2)]
        );
    }

    #[test]
    fn runlist_rejects_malformed() {
        let cases: [&[u8]; 10] = [
            &[],                                                     // not even the terminator
            &[0x21, 0x18, 0x34],                                     // field cut short
            &[0x21, 0x18, 0x34, 0x56],                               // no terminator
            &[0x10, 0x05, 0x00],                                     // no length field
            &[0x09, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0x00],                // 9-byte length
            &[0x91, 0x01, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0x00],          // 9-byte offset
            &[0x11, 0x00, 0x10, 0x00],                               // zero-length run
            &[0x11, 0x08, 0xF0, 0x00],                               // LCN below zero
            &[0x08, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00], // length past 2^63
            &[0x08, 0, 0, 0, 0, 0, 0, 0, 0x40, 0x08, 0, 0, 0, 0, 0, 0, 0, 0x40, 0x00], // total past 2^63
        ];
        for c in cases {
            let r = decode_runlist(c);
            assert!(matches!(r, Err(MftError::BadRunlist)), "{c:02X?}: {r:?}");
        }
    }
}
