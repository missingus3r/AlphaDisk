//! NTFS boot sector (`$Boot`, first sector of the volume).
use super::MftError;

/// Volume geometry from the boot sector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NtfsGeometry {
    pub bytes_per_sector: u32,
    pub cluster_size: u64,
    /// First cluster of `$MFT`.
    pub mft_lcn: u64,
    /// Bytes per FILE record (1024 almost everywhere, 4096 on 4Kn disks).
    pub record_size: u32,
}

/// NTFS clusters go up to 2 MiB.
const MAX_CLUSTER: u64 = 2 << 20;
const MAX_RECORD: u64 = 64 << 10;

/// Reads the geometry from the first sector of an NTFS volume (`OEM "NTFS    "`, `0x55AA` at 510).
pub fn parse_boot(sector: &[u8]) -> Result<NtfsGeometry, MftError> {
    let s = sector.get(..512).ok_or(MftError::Truncated)?;
    if &s[3..11] != b"NTFS    " {
        return Err(MftError::BadBoot);
    }
    if s[510..512] != [0x55, 0xAA] {
        return Err(MftError::BadSignature);
    }
    let bps = u16::from_le_bytes([s[0x0B], s[0x0C]]) as u64;
    if !bps.is_power_of_two() || !(256..=4096).contains(&bps) {
        return Err(MftError::BadBoot);
    }
    // Sectors per cluster: a plain count up to 0x80; above, 2^(256 - v) (clusters over 64 KiB).
    let spc = match s[0x0D] {
        v @ 1..=0x80 if v.is_power_of_two() => v as u64,
        v @ 0x81..=0xFF => 1u64.checked_shl(256 - v as u32).ok_or(MftError::BadBoot)?,
        _ => return Err(MftError::BadBoot),
    };
    let cluster_size = bps.checked_mul(spc).filter(|&c| c <= MAX_CLUSTER).ok_or(MftError::BadBoot)?;
    let mft_lcn = u64::from_le_bytes(s[0x30..0x38].try_into().map_err(|_| MftError::Truncated)?);
    if mft_lcn == 0 {
        return Err(MftError::BadBoot);
    }
    // Clusters per FILE record: n clusters when positive, 2^-n bytes when negative.
    let record_size = match s[0x40] as i8 {
        n @ 1..=i8::MAX => cluster_size * n as u64,
        n @ i8::MIN..=-1 => 1u64.checked_shl(n.unsigned_abs() as u32).unwrap_or(u64::MAX),
        0 => return Err(MftError::BadBoot),
    };
    if !record_size.is_power_of_two() || !(512..=MAX_RECORD).contains(&record_size) {
        return Err(MftError::BadBoot);
    }
    Ok(NtfsGeometry { bytes_per_sector: bps as u32, cluster_size, mft_lcn, record_size: record_size as u32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Boot sector with the given bytes/sector, raw sectors/cluster byte, `$MFT` LCN and raw clusters/record.
    fn boot(bps: u16, spc: u8, mft_lcn: u64, cpr: u8) -> Vec<u8> {
        let mut s = vec![0u8; 512];
        s[0..3].copy_from_slice(&[0xEB, 0x52, 0x90]);
        s[3..11].copy_from_slice(b"NTFS    ");
        s[0x0B..0x0D].copy_from_slice(&bps.to_le_bytes());
        s[0x0D] = spc;
        s[0x28..0x30].copy_from_slice(&1_953_523_711u64.to_le_bytes());
        s[0x30..0x38].copy_from_slice(&mft_lcn.to_le_bytes());
        s[0x38..0x40].copy_from_slice(&2u64.to_le_bytes());
        s[0x40] = cpr;
        s[0x44] = 0x01;
        s[510] = 0x55;
        s[511] = 0xAA;
        s
    }

    #[test]
    fn boot_sector_parses_geometry() {
        let g = parse_boot(&boot(512, 8, 786_432, 0xF6)).unwrap();
        assert_eq!(g, NtfsGeometry { bytes_per_sector: 512, cluster_size: 4096, mft_lcn: 786_432, record_size: 1024 });
    }

    #[test]
    fn boot_cluster_and_record_encodings() {
        // Large clusters: a byte above 0x80 is a negative power of two (2^(256-v) sectors).
        let g = parse_boot(&boot(512, 0xF8, 10, 0xF6)).unwrap();
        assert_eq!((g.cluster_size, g.record_size), (128 << 10, 1024));
        let g = parse_boot(&boot(512, 0xF4, 10, 0xF6)).unwrap();
        assert_eq!(g.cluster_size, 2 << 20);
        // 0x80 itself is a plain count (128 sectors).
        assert_eq!(parse_boot(&boot(512, 0x80, 10, 0xF6)).unwrap().cluster_size, 64 << 10);
        // Positive clusters per record: record = n clusters.
        let g = parse_boot(&boot(512, 1, 10, 2)).unwrap();
        assert_eq!((g.cluster_size, g.record_size), (512, 1024));
        // 4Kn disk.
        let g = parse_boot(&boot(4096, 1, 10, 0xF4)).unwrap();
        assert_eq!((g.bytes_per_sector, g.cluster_size, g.record_size), (4096, 4096, 4096));
    }

    #[test]
    fn boot_rejects_non_ntfs() {
        let mut fat = boot(512, 8, 786_432, 0xF6);
        fat[3..11].copy_from_slice(b"MSDOS5.0");
        assert!(matches!(parse_boot(&fat), Err(MftError::BadBoot)));
        assert!(matches!(parse_boot(&[0u8; 512]), Err(MftError::BadBoot)));
        assert!(matches!(parse_boot(&boot(512, 8, 1, 0xF6)[..511]), Err(MftError::Truncated)));
        let mut unsigned = boot(512, 8, 786_432, 0xF6);
        unsigned[510] = 0;
        assert!(matches!(parse_boot(&unsigned), Err(MftError::BadSignature)));
        // Out-of-range geometry.
        for (bps, spc, lcn, cpr) in [
            (0, 8, 1, 0xF6),      // no sector size
            (500, 8, 1, 0xF6),    // not a power of two
            (8192, 8, 1, 0xF6),   // too big
            (512, 0, 1, 0xF6),    // no sectors per cluster
            (512, 3, 1, 0xF6),    // not a power of two
            (512, 0xF0, 1, 0xF6), // 2^16 sectors: 32 MiB clusters
            (512, 0x81, 1, 0xF6), // 2^127 sectors
            (512, 8, 0, 0xF6),    // $MFT over the boot sector
            (512, 8, 1, 0),       // no record size
            (512, 8, 1, 0x80),    // 2^128-byte records
            (512, 8, 1, 0xF8),    // 256-byte records
            (512, 8, 1, 3),       // 3 clusters: not a power of two
            (512, 128, 1, 2),     // 128 KiB records
        ] {
            let r = parse_boot(&boot(bps, spc, lcn, cpr));
            assert!(matches!(r, Err(MftError::BadBoot)), "{bps} {spc} {lcn} {cpr}: {r:?}");
        }
    }
}
