//! Test-only builders for NTFS structures: attributes, FILE records with real update sequence fixups,
//! runlists, boot sectors and whole volume images.

pub const USN: u16 = 0x0007;
pub const USA_OFF: usize = 0x30;

pub fn ft(unix: i64) -> u64 {
    (unix + 11_644_473_600) as u64 * 10_000_000 + 1_234_567
}
pub fn align8(n: usize) -> usize {
    (n + 7) & !7
}
pub fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}
pub fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}
pub fn put64(b: &mut [u8], o: usize, v: u64) {
    b[o..o + 8].copy_from_slice(&v.to_le_bytes());
}
pub fn put_units(b: &mut [u8], o: usize, units: &[u16]) {
    for (i, u) in units.iter().enumerate() {
        put16(b, o + 2 * i, *u);
    }
}
pub fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub fn resident(ty: u32, name: &str, value: &[u8]) -> Vec<u8> {
    let nm = utf16(name);
    let value_off = align8(0x18 + 2 * nm.len());
    let len = align8(value_off + value.len());
    let mut a = vec![0u8; len];
    put32(&mut a, 0, ty);
    put32(&mut a, 4, len as u32);
    a[9] = nm.len() as u8;
    put16(&mut a, 0x0A, 0x18);
    put32(&mut a, 0x10, value.len() as u32);
    put16(&mut a, 0x14, value_off as u16);
    put_units(&mut a, 0x18, &nm);
    a[value_off..value_off + value.len()].copy_from_slice(value);
    a
}

#[derive(Clone, Copy)]
pub struct NonRes<'a> {
    pub flags: u16,
    pub start_vcn: u64,
    pub alloc: u64,
    pub size: u64,
    pub compressed: Option<u64>,
    pub runs: &'a [u8],
}

/// Uncompressed, not sparse, starting at VCN 0.
pub fn plain(alloc: u64, size: u64, runs: &[u8]) -> NonRes<'_> {
    NonRes { flags: 0, start_vcn: 0, alloc, size, compressed: None, runs }
}
/// Compressed or sparse (`flags`), starting at VCN 0, with its compressed size.
pub fn packed(flags: u16, alloc: u64, size: u64, compressed: u64, runs: &[u8]) -> NonRes<'_> {
    NonRes { flags, start_vcn: 0, alloc, size, compressed: Some(compressed), runs }
}

pub fn nonresident(ty: u32, name: &str, n: &NonRes) -> Vec<u8> {
    let nm = utf16(name);
    let header = if n.compressed.is_some() { 0x48 } else { 0x40 };
    let run_off = align8(header + 2 * nm.len());
    let len = align8(run_off + n.runs.len());
    let mut a = vec![0u8; len];
    put32(&mut a, 0, ty);
    put32(&mut a, 4, len as u32);
    a[8] = 1;
    a[9] = nm.len() as u8;
    put16(&mut a, 0x0A, header as u16);
    put16(&mut a, 0x0C, n.flags);
    put64(&mut a, 0x10, n.start_vcn);
    put64(&mut a, 0x18, n.start_vcn + 99);
    put16(&mut a, 0x20, run_off as u16);
    put16(&mut a, 0x22, if n.flags & 0x00FF != 0 { 4 } else { 0 });
    put64(&mut a, 0x28, n.alloc);
    put64(&mut a, 0x30, n.size);
    put64(&mut a, 0x38, n.size);
    if let Some(c) = n.compressed {
        put64(&mut a, 0x40, c);
    }
    put_units(&mut a, header, &nm);
    a[run_off..run_off + n.runs.len()].copy_from_slice(n.runs);
    a
}

/// Value of an `$ATTRIBUTE_LIST` naming `(attribute type, starting VCN, file reference)` entries.
pub fn attr_list_value(entries: &[(u32, u64, u64)]) -> Vec<u8> {
    let mut v = vec![0u8; 0x20 * entries.len()];
    for (i, (ty, vcn, r)) in entries.iter().enumerate() {
        let o = 0x20 * i;
        put32(&mut v, o, *ty);
        put16(&mut v, o + 4, 0x20);
        v[o + 7] = 0x1A;
        put64(&mut v, o + 8, *vcn);
        put64(&mut v, o + 0x10, *r);
        put16(&mut v, o + 0x18, i as u16);
    }
    v
}

/// Builds FILE records (NTFS 3.1 layout) attribute by attribute.
pub struct RecordBuilder {
    pub size: usize,
    pub seq: u16,
    pub flags: u16,
    pub base: u64,
    pub attrs: Vec<Vec<u8>>,
}

impl RecordBuilder {
    pub fn new() -> Self {
        RecordBuilder { size: 1024, seq: 3, flags: 0x0001, base: 0, attrs: vec![] }
    }
    pub fn size(mut self, size: usize) -> Self {
        self.size = size;
        self
    }
    pub fn flags(mut self, flags: u16) -> Self {
        self.flags = flags;
        self
    }
    pub fn base(mut self, base: u64) -> Self {
        self.base = base;
        self
    }
    pub fn attr(mut self, a: Vec<u8>) -> Self {
        self.attrs.push(a);
        self
    }
    pub fn std_info(self, mtime_ft: u64, attributes: u32) -> Self {
        let mut v = vec![0u8; 0x48];
        put64(&mut v, 0x00, mtime_ft - 99);
        put64(&mut v, 0x08, mtime_ft);
        put64(&mut v, 0x10, mtime_ft + 1);
        put64(&mut v, 0x18, mtime_ft + 2);
        put32(&mut v, 0x20, attributes);
        self.attr(resident(0x10, "", &v))
    }
    pub fn file_name_units(self, parent: u64, parent_seq: u16, units: &[u16], ns: u8) -> Self {
        let mut v = vec![0u8; 0x42 + 2 * units.len()];
        put64(&mut v, 0, parent | (parent_seq as u64) << 48);
        put64(&mut v, 0x28, 8192);
        put64(&mut v, 0x30, 7777);
        v[0x40] = units.len() as u8;
        v[0x41] = ns;
        put_units(&mut v, 0x42, units);
        self.attr(resident(0x30, "", &v))
    }
    pub fn file_name(self, parent: u64, parent_seq: u16, name: &str, ns: u8) -> Self {
        self.file_name_units(parent, parent_seq, &utf16(name), ns)
    }
    pub fn data(self, name: &str, len: usize) -> Self {
        self.attr(resident(0x80, name, &vec![0xAB; len]))
    }
    pub fn nonres_data(self, name: &str, n: NonRes) -> Self {
        self.attr(nonresident(0x80, name, &n))
    }
    /// A resident `$ATTRIBUTE_LIST` of `(attribute type, file reference)` entries, all at VCN 0.
    pub fn attr_list(self, refs: &[(u32, u64)]) -> Self {
        let entries: Vec<(u32, u64, u64)> = refs.iter().map(|&(ty, r)| (ty, 0, r)).collect();
        self.attr(resident(0x20, "", &attr_list_value(&entries)))
    }
    pub fn first_attr(&self) -> usize {
        align8(USA_OFF + 2 * (self.size / 512 + 1))
    }
    pub fn attr_offsets(&self) -> Vec<usize> {
        let mut off = self.first_attr();
        self.attrs
            .iter()
            .map(|a| {
                let o = off;
                off += a.len();
                o
            })
            .collect()
    }
    /// The record as a reader sees it once the fixups are applied.
    pub fn logical(&self) -> Vec<u8> {
        let mut r = vec![0u8; self.size];
        r[0..4].copy_from_slice(b"FILE");
        put16(&mut r, 4, USA_OFF as u16);
        put16(&mut r, 6, (self.size / 512 + 1) as u16);
        put64(&mut r, 8, 0x1234_5678);
        put16(&mut r, 0x10, self.seq);
        put16(&mut r, 0x12, 1);
        put16(&mut r, 0x14, self.first_attr() as u16);
        put16(&mut r, 0x16, self.flags);
        put32(&mut r, 0x1C, self.size as u32);
        put64(&mut r, 0x20, self.base);
        put16(&mut r, 0x28, self.attrs.len() as u16);
        put32(&mut r, 0x2C, 42);
        let mut off = self.first_attr();
        for a in &self.attrs {
            r[off..off + a.len()].copy_from_slice(a);
            off += a.len();
        }
        put32(&mut r, off, 0xFFFF_FFFF);
        put32(&mut r, 0x18, (off + 8) as u32);
        r
    }
    /// On-disk bytes: the logical record protected by the update sequence.
    pub fn build(&self) -> Vec<u8> {
        let mut r = self.logical();
        protect(&mut r, 512);
        r
    }
}

/// Saves the last u16 of every `stride` into the update sequence array and stamps the USN there.
pub fn protect(r: &mut [u8], stride: usize) {
    put16(r, USA_OFF, USN);
    for i in 0..r.len() / stride {
        let t = (i + 1) * stride - 2;
        let tail = u16::from_le_bytes([r[t], r[t + 1]]);
        put16(r, USA_OFF + 2 + 2 * i, tail);
        put16(r, t, USN);
    }
}

/// Mapping pairs for `(lcn, clusters)` runs (`None` = sparse), with the `0x00` terminator.
pub fn encode_runs(runs: &[(Option<u64>, u64)]) -> Vec<u8> {
    fn unsigned_len(v: u64) -> usize {
        (1..=8).find(|&n| n == 8 || v >> (8 * n) == 0).unwrap()
    }
    fn signed_len(v: i64) -> usize {
        (1..=8).find(|&n| n == 8 || (v << (64 - 8 * n)) >> (64 - 8 * n) == v).unwrap()
    }
    let mut out = Vec::new();
    let mut prev: i64 = 0;
    for &(lcn, clusters) in runs {
        let ll = unsigned_len(clusters);
        let (ol, delta) = match lcn {
            Some(l) => {
                let d = l as i64 - prev;
                prev = l as i64;
                (signed_len(d), d)
            }
            None => (0, 0),
        };
        out.push((ol << 4 | ll) as u8);
        out.extend_from_slice(&clusters.to_le_bytes()[..ll]);
        out.extend_from_slice(&delta.to_le_bytes()[..ol]);
    }
    out.push(0);
    out
}

/// NTFS boot sector: bytes per sector, raw sectors-per-cluster byte, `$MFT` LCN, raw clusters-per-record byte.
pub fn boot_sector(bps: u16, spc: u8, mft_lcn: u64, cpr: u8, total_sectors: u64) -> Vec<u8> {
    let mut s = vec![0u8; 512];
    s[0..3].copy_from_slice(&[0xEB, 0x52, 0x90]);
    s[3..11].copy_from_slice(b"NTFS    ");
    s[0x0B..0x0D].copy_from_slice(&bps.to_le_bytes());
    s[0x0D] = spc;
    s[0x28..0x30].copy_from_slice(&total_sectors.to_le_bytes());
    s[0x30..0x38].copy_from_slice(&mft_lcn.to_le_bytes());
    s[0x38..0x40].copy_from_slice(&2u64.to_le_bytes());
    s[0x40] = cpr;
    s[0x44] = 0x01;
    s[510] = 0x55;
    s[511] = 0xAA;
    s
}

/// A raw volume image: boot sector, `$MFT` scattered over `mft_pieces` (`(lcn, clusters)` in VCN order) and
/// free-standing blobs (such as a non-resident attribute list) at given LCNs.
pub struct Volume {
    pub cluster: u64,
    pub record: usize,
    pub clusters: u64,
    pub mft_pieces: Vec<(u64, u64)>,
    pub records: Vec<(u64, Vec<u8>)>,
    pub blobs: Vec<(u64, Vec<u8>)>,
}

impl Volume {
    pub fn image(&self) -> Vec<u8> {
        let cs = self.cluster as usize;
        let mut img = vec![0u8; self.clusters as usize * cs];
        let spc = (self.cluster / 512) as u8;
        let cpr = -(self.record.trailing_zeros() as i8) as u8;
        let total_sectors = self.clusters * self.cluster / 512 - 1;
        img[..512].copy_from_slice(&boot_sector(512, spc, self.mft_pieces[0].0, cpr, total_sectors));
        let mft_len: u64 = self.mft_pieces.iter().map(|p| p.1).sum::<u64>() * self.cluster;
        let mut mft = vec![0u8; mft_len as usize];
        for (n, bytes) in &self.records {
            let o = *n as usize * self.record;
            mft[o..o + bytes.len()].copy_from_slice(bytes);
        }
        let mut logical = 0usize;
        for &(lcn, n) in &self.mft_pieces {
            let len = n as usize * cs;
            let at = lcn as usize * cs;
            img[at..at + len].copy_from_slice(&mft[logical..logical + len]);
            logical += len;
        }
        for (lcn, bytes) in &self.blobs {
            let at = *lcn as usize * cs;
            img[at..at + bytes.len()].copy_from_slice(bytes);
        }
        img
    }
}
