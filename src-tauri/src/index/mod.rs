//! In-memory file index (struct of arrays). Entries are never reused: removals are tombstones.
//!
//! Names live in one UTF-8 arena. Their lowercase form is not stored when the name has no capitals, nor when
//! ASCII lowercasing gives it (lowercased on the fly, see `NAME_FOLD`); only the other names keep a lowercase
//! copy, right after the name. Children are a CSR built by `finalize`, plus a map for entries inserted
//! afterwards. Totals are kept per folder in a dense vector.
use crate::categories::{classify_ext, location_category, unix_location_category, MODEL_EXTS};
use crate::model::{Category, CATEGORY_COUNT};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Write};

pub type EntryId = u32;
/// Volume root. Its name is the root name (`"C:"`, or the root path in tests/walks).
pub const ROOT: EntryId = 0;


/// The folder bit of every entry with a rank: a folder's ordinal is the number of folders before it.
/// One counter per 64-bit word, so a rank is one `popcount`. Valid because an entry's DIR bit never changes.
#[derive(Default)]
struct DirRank {
    words: Vec<u64>,
    /// Folders in `words[..k]`.
    before: Vec<u32>,
    len: u32,
    ones: u32,
}

impl DirRank {
    /// `live`: grow with `room`.
    fn push(&mut self, is_dir: bool, live: bool) {
        if self.len % 64 == 0 {
            room(&mut self.words, 1, live);
            room(&mut self.before, 1, live);
            self.before.push(self.ones);
            self.words.push(0);
        }
        if is_dir {
            *self.words.last_mut().unwrap() |= 1 << (self.len % 64);
            self.ones += 1;
        }
        self.len += 1;
    }

    fn rank(&self, id: u32) -> u32 {
        let w = (id / 64) as usize;
        self.before[w] + (self.words[w] & ((1u64 << (id % 64)) - 1)).count_ones()
    }

    fn from_flags(flags: &[u8]) -> DirRank {
        let mut r = DirRank::default();
        r.words.reserve_exact(flags.len().div_ceil(64));
        r.before.reserve_exact(flags.len().div_ceil(64));
        for &f in flags {
            r.push(f & Flags::DIR != 0, false);
        }
        r
    }

    fn shrink(&mut self) {
        self.words.shrink_to_fit();
        self.before.shrink_to_fit();
    }

    fn heap_bytes(&self) -> usize {
        self.words.capacity() * 8 + self.before.capacity() * 4
    }
}
/// No entry / no record in the MFT record map.
const NO_LINK: u32 = u32::MAX;
/// Marks a `size` slot whose real value is in `Index::big`.
const BIG: u32 = u32::MAX;
const MAX_DEPTH: usize = 4096;

// `cat`: bits 0-3 the category, bits 4-5 the state of the name's lowercase form. Whatever the state, the
// lowercase name is its source (the copy for `NAME_COPY*`, the name otherwise) with ASCII lowercasing applied.
const CAT_BITS: u8 = 0x0F;
const NAME_BITS: u8 = 0x30;
/// No capitals: the name is its own lowercase.
const NAME_SAME: u8 = 0x00;
/// `to_lowercase(name) == ASCII-lowercase(name) != name`: lowercased on the fly.
const NAME_FOLD: u8 = 0x10;
/// Lowercase copy right after the name in the arena, same byte length.
const NAME_COPY: u8 = 0x20;
/// Copy right after the name, its length in `low_len`.
const NAME_COPY_LEN: u8 = 0x30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Flags(pub u8);

impl Flags {
    pub const DIR: u8 = 1;
    pub const HIDDEN: u8 = 2;
    pub const SYSTEM: u8 = 4;
    pub const REPARSE: u8 = 8;
    pub const DELETED: u8 = 16;
    pub const LINK_SECONDARY: u8 = 32;
    pub const NO_ACCESS: u8 = 64;

    pub fn has(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
}

pub struct NewEntry<'a> {
    pub parent: EntryId,
    pub name: &'a str,
    pub size: u64,
    pub alloc: u64,
    pub mtime: i64,
    pub flags: Flags,
}

/// Totals of a folder's subtree (files only; secondary hard links are not counted), in bytes.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DirTotals {
    pub alloc: u64,
    pub size: u64,
    pub files: u64,
    /// Allocated bytes per category.
    pub by_cat: [u64; CATEGORY_COUNT],
}

/// What a folder stores: 52 bytes. `files` and `by_cat` (allocation units) saturate at `u32::MAX`. The allocated
/// total is not stored: every counted file is in exactly one category, so it is the sum of `by_cat` (a volume
/// has at most 2³² clusters, so on a real disk no category of a folder can saturate).
#[derive(Clone, Copy, Default)]
#[repr(C, packed(4))]
struct Totals {
    size: u64,
    files: u32,
    by_cat: [u32; CATEGORY_COUNT],
}

impl Totals {
    fn add(&mut self, o: &Totals) {
        self.size = self.size.saturating_add(o.size);
        self.files = self.files.saturating_add(o.files);
        for i in 0..CATEGORY_COUNT {
            self.by_cat[i] = self.by_cat[i].saturating_add(o.by_cat[i]);
        }
    }
    fn sub(&mut self, o: &Totals) {
        self.size = self.size.saturating_sub(o.size);
        self.files = self.files.saturating_sub(o.files);
        for i in 0..CATEGORY_COUNT {
            self.by_cat[i] = self.by_cat[i].saturating_sub(o.by_cat[i]);
        }
    }
    /// One file of `units` allocation units (`unit` bytes each).
    fn of_file(size: u64, units: u32, _unit: u32, cat: Category) -> Totals {
        let mut t = Totals { size, files: 1, by_cat: [0; CATEGORY_COUNT] };
        t.by_cat[cat as usize] = units;
        t
    }
    /// The public view: category bytes are units times `unit`, and the allocated total is their sum.
    fn view(&self, unit: u32) -> DirTotals {
        let mut by_cat = [0u64; CATEGORY_COUNT];
        for i in 0..CATEGORY_COUNT {
            by_cat[i] = self.by_cat[i] as u64 * unit as u64;
        }
        DirTotals { alloc: by_cat.iter().sum(), size: self.size, files: self.files as u64, by_cat }
    }
}

/// Progress counters of a scan in flight.
#[derive(Clone, Debug, Default)]
pub struct ScanProgress {
    pub files: u64,
    pub bytes: u64,
    pub by_cat: [u64; CATEGORY_COUNT],
}

pub struct Index {
    root_name: String,
    parent: Vec<u32>,
    /// Size in bytes, or `BIG` when it does not fit: the real size is then in `big`.
    size: Vec<u32>,
    /// Real sizes of the files of `u32::MAX` bytes or more (a dead entry may keep its line).
    big: HashMap<EntryId, u64>,
    /// Allocated size in units of `unit` bytes (saturated at `u32::MAX`).
    alloc: Vec<u32>,
    /// Unix seconds, clamped to `0..=u32::MAX`.
    mtime: Vec<u32>,
    /// Bytes per allocation unit of the volume (>= 1).
    unit: u32,
    flags: Vec<u8>,
    /// Category (`CAT_BITS`) and the state of the name's lowercase form (`NAME_BITS`).
    cat: Vec<u8>,
    name_off: Vec<u32>,
    name_len: Vec<u16>,
    /// Length of the lowercase copy, only for `NAME_COPY_LEN` entries (non-ASCII names whose length changes).
    low_len: HashMap<EntryId, u16>,
    /// The folder bit of every entry, ranked: a folder's ordinal is the number of folders before it.
    dirs: DirRank,
    totals: Vec<Totals>,
    arena: String,
    /// Folders that existed at the last `finalize`; `csr_start` has `csr_dirs + 1` slots, one per folder ordinal.
    /// Folders created later (ordinal >= `csr_dirs`) have their children only in `extra`.
    csr_dirs: usize,
    csr_start: Vec<u32>,
    csr_list: Vec<u32>,
    /// Children added after the last `finalize`, or moved by `rename`.
    extra: HashMap<EntryId, Vec<EntryId>>,
    change: u64,
    /// Entries marked deleted since this index was built (each one of a removed subtree counts).
    tombstones: usize,
    /// Arena bytes left behind by `rename` (the old name and its lowercase copy).
    dead_bytes: usize,
    /// MFT mode only (empty in walk mode). MFT record → its first (primary) entry, `NO_LINK` when none;
    /// dense, indexed by record number.
    rec_first: Vec<u32>,
    /// MFT record → its other entries (further hard links), for the few records that have more than one.
    rec_more: HashMap<u32, Vec<EntryId>>,
    /// Entry → MFT record, `NO_LINK` when none; dense, indexed by entry id.
    entry_rec: Vec<u32>,
}

/// Unix seconds as the stored u32: before 1970 is 0, past 2106 saturates.
fn clamp_mtime(t: i64) -> u32 {
    t.clamp(0, u32::MAX as i64) as u32
}

fn clamp_len(s: &str) -> &str {
    if s.len() <= u16::MAX as usize {
        return s;
    }
    let mut end = u16::MAX as usize;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Makes room for `extra` more items in a column. A bulk load lets `Vec` double (amortized); a finalized index
/// (`live`: its columns were trimmed to fit) grows by about 1/64 instead. Doubling would commit hundreds of MB
/// that are never used for the first file created after a pass (the page file is off on this machine, so
/// committed memory is what runs out).
fn room<T>(v: &mut Vec<T>, extra: usize, live: bool) {
    if live && v.capacity() - v.len() < extra {
        v.reserve_exact((v.len() / 64).max(extra).max(256));
    }
}

/// `room` for the name arena.
fn room_str(s: &mut String, extra: usize, live: bool) {
    if live && s.capacity() - s.len() < extra {
        s.reserve_exact((s.len() / 64).max(extra).max(4096));
    }
}

/// What a name's lowercase form needs.
enum Lower {
    /// Nothing: the name has no capitals.
    Same,
    /// Nothing stored: ASCII lowercasing gives it.
    Fold,
    /// A copy (`to_lowercase`, clamped to `u16::MAX` bytes like the name).
    Copy(String),
}

fn lower_of(name: &str) -> Lower {
    if name.is_ascii() {
        return if name.bytes().any(|b| b.is_ascii_uppercase()) { Lower::Fold } else { Lower::Same };
    }
    let mut lower = name.to_lowercase();
    if lower == name {
        Lower::Same
    } else if lower.len() == name.len() && lower.bytes().zip(name.bytes()).all(|(l, n)| l == n.to_ascii_lowercase()) {
        Lower::Fold
    } else {
        lower.truncate(clamp_len(&lower).len());
        Lower::Copy(lower)
    }
}

/// Where `append_name` put a name, and the state of its lowercase form (with the copy's length).
struct NameAt {
    off: u32,
    len: u16,
    state: u8,
    low_len: u16,
}

/// Appends `name` (clamped to `u16::MAX` bytes) and, when it needs one, its lowercase copy right after it.
/// `live`: the arena grows a little at a time (`room_str`).
fn append_name(arena: &mut String, name: &str, live: bool) -> NameAt {
    let name = clamp_len(name);
    let low = lower_of(name);
    room_str(arena, name.len() + if let Lower::Copy(l) = &low { l.len() } else { 0 }, live);
    let off = arena.len() as u32;
    let len = name.len() as u16;
    arena.push_str(name);
    match low {
        Lower::Same => NameAt { off, len, state: NAME_SAME, low_len: len },
        Lower::Fold => NameAt { off, len, state: NAME_FOLD, low_len: len },
        Lower::Copy(l) => {
            arena.push_str(&l);
            NameAt { off, len, state: if l.len() == name.len() { NAME_COPY } else { NAME_COPY_LEN }, low_len: l.len() as u16 }
        }
    }
}

// ---- snapshot encoding (`write_to` / `read_from`) ----

/// Bytes moved per write or read call while encoding or decoding a column.
const IO_CHUNK: usize = 1 << 20;
/// Longest root name accepted when reading.
const MAX_ROOT_NAME: u32 = 32 << 10;

fn bad_data(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("saved index: {msg}"))
}

/// Writes one fixed-size value per item, in chunks.
fn put_col<const N: usize>(w: &mut impl Write, buf: &mut Vec<u8>, items: impl Iterator<Item = [u8; N]>) -> io::Result<()> {
    buf.clear();
    for v in items {
        buf.extend_from_slice(&v);
        if buf.len() >= IO_CHUNK {
            w.write_all(buf)?;
            buf.clear();
        }
    }
    w.write_all(buf)?;
    buf.clear();
    Ok(())
}

/// Reads `n` fixed-size values, in chunks. The vector is reserved up front, failing cleanly (not aborting)
/// when `n` is more than memory allows.
fn get_col<T, const N: usize>(r: &mut impl Read, n: usize, f: impl Fn([u8; N]) -> T) -> io::Result<Vec<T>> {
    let mut out: Vec<T> = Vec::new();
    out.try_reserve_exact(n).map_err(|_| bad_data("column too large"))?;
    let mut buf = vec![0u8; (IO_CHUNK / N) * N];
    let mut left = n;
    while left > 0 {
        let k = left.min(buf.len() / N);
        let bytes = &mut buf[..k * N];
        r.read_exact(bytes)?;
        out.extend(bytes.chunks_exact(N).map(|c| {
            let mut a = [0u8; N];
            a.copy_from_slice(c);
            f(a)
        }));
        left -= k;
    }
    Ok(out)
}

fn get_u8(r: &mut impl Read) -> io::Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn get_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn get_u64(r: &mut impl Read) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

impl Index {
    /// An index with 1-byte allocation units (tests, hand-built indexes).
    pub fn new(root_name: &str) -> Self {
        Self::with_unit(root_name, 1)
    }

    /// `unit`: bytes per allocation unit (clamped to 1..=u32::MAX).
    pub fn with_unit(root_name: &str, unit: u64) -> Self {
        let mut idx = Index {
            unit: unit.clamp(1, u32::MAX as u64) as u32,
            root_name: root_name.trim_end_matches(['\\', '/']).to_string(),
            parent: vec![],
            size: vec![],
            big: HashMap::new(),
            alloc: vec![],
            mtime: vec![],
            flags: vec![],
            cat: vec![],
            name_off: vec![],
            name_len: vec![],
            low_len: HashMap::new(),
            dirs: DirRank::default(),
            totals: vec![],
            arena: String::new(),
            csr_dirs: 0,
            csr_start: vec![],
            csr_list: vec![],
            extra: HashMap::new(),
            change: 0,
            tombstones: 0,
            dead_bytes: 0,
            rec_first: vec![],
            rec_more: HashMap::new(),
            entry_rec: vec![],
        };
        let root = idx.root_name.clone();
        idx.push(ROOT, &root, 0, 0, 0, Flags(Flags::DIR));
        idx
    }

    fn to_units(&self, bytes: u64) -> u32 {
        bytes.div_ceil(self.unit as u64).min(u32::MAX as u64) as u32
    }

    /// Folder ordinal (index into `totals` and `csr_start`): the only place that reads it.
    fn dir_ord(&self, id: EntryId) -> Option<u32> {
        (self.flags.get(id as usize)? & Flags::DIR != 0).then(|| self.dirs.rank(id))
    }

    /// True once `finalize` (or a load) built the CSR; later changes are live and grow the columns gradually.
    fn finalized(&self) -> bool {
        self.csr_dirs > 0
    }

    fn size_at(&self, i: usize) -> u64 {
        match self.size[i] {
            BIG => self.big.get(&(i as EntryId)).copied().unwrap_or(0),
            s => s as u64,
        }
    }

    /// Stores the size of entry `id` (already in the column), keeping `big` in step.
    fn set_size(&mut self, id: EntryId, size: u64) {
        match u32::try_from(size) {
            Ok(v) if v != BIG => {
                self.size[id as usize] = v;
                self.big.remove(&id);
            }
            _ => {
                self.size[id as usize] = BIG;
                self.big.insert(id, size);
            }
        }
    }

    /// Appends the size of the entry just pushed (`id` is its slot).
    fn push_size(&mut self, id: EntryId, size: u64) {
        self.size.push(0);
        self.set_size(id, size);
    }

    fn alloc_at(&self, i: usize) -> u64 {
        self.alloc[i] as u64 * self.unit as u64
    }

    fn cat_at(&self, i: usize) -> Category {
        Category::from_u8(self.cat[i] & CAT_BITS)
    }

    /// The only writer of a category: keeps the name's state bits.
    fn set_cat(&mut self, i: usize, c: Category) {
        self.cat[i] = (self.cat[i] & NAME_BITS) | c as u8;
    }

    /// Byte range of the source of the lowercase name, and whether it still needs ASCII lowercasing. The states
    /// are mixed from one entry to the next, so this takes no branch on them but the rare `NAME_COPY_LEN` one
    /// (a `match` here cost search loops a mispredicted jump per name).
    #[inline]
    fn lower_range(&self, id: EntryId) -> (usize, usize, bool) {
        let i = id as usize;
        let off = self.name_off[i] as usize;
        let len = self.name_len[i] as usize;
        let state = self.cat[i] & NAME_BITS;
        // Both copy states have the copy right after the name.
        let start = off + if state & NAME_COPY != 0 { len } else { 0 };
        let low = if state == NAME_COPY_LEN {
            let l = self.low_len.get(&id).copied();
            debug_assert!(l.is_some(), "no lowercase length for {id}");
            l.unwrap_or(0) as usize
        } else {
            len
        };
        (start, start + low, state == NAME_FOLD)
    }

    /// Bytes of the lowercase copy stored after the name (0 when there is none).
    fn copy_len(&self, id: EntryId) -> usize {
        let (s, e, _) = self.lower_range(id);
        if s == self.name_off[id as usize] as usize {
            0
        } else {
            e - s
        }
    }

    /// Source bytes of the lowercase name, and whether they still need ASCII lowercasing.
    #[inline]
    fn lower_src(&self, id: EntryId) -> (&[u8], bool) {
        let (s, e, fold) = self.lower_range(id);
        (&self.arena.as_bytes()[s..e], fold)
    }

    /// Appends the lowercase name to `out`.
    fn push_lower(&self, id: EntryId, out: &mut String) {
        let (s, e, fold) = self.lower_range(id);
        let at = out.len();
        out.push_str(&self.arena[s..e]);
        if fold {
            out[at..].make_ascii_lowercase();
        }
    }

    fn push(&mut self, parent: EntryId, name: &str, size: u64, alloc: u64, mtime: i64, flags: Flags) -> EntryId {
        let id = self.parent.len() as EntryId;
        // Finalized: a live change, so the columns grow a little at a time.
        let live = self.finalized();
        room(&mut self.parent, 1, live);
        room(&mut self.size, 1, live);
        room(&mut self.alloc, 1, live);
        room(&mut self.mtime, 1, live);
        room(&mut self.flags, 1, live);
        room(&mut self.cat, 1, live);
        room(&mut self.name_off, 1, live);
        room(&mut self.name_len, 1, live);
        if flags.has(Flags::DIR) {
            room(&mut self.totals, 1, live);
        }
        let at = append_name(&mut self.arena, name, live);
        self.parent.push(parent);
        self.push_size(id, size);
        self.alloc.push(self.to_units(alloc));
        self.mtime.push(clamp_mtime(mtime));
        self.flags.push(flags.0);
        self.cat.push(at.state | Category::Other as u8);
        self.name_off.push(at.off);
        self.name_len.push(at.len);
        if at.state == NAME_COPY_LEN {
            self.low_len.insert(id, at.low_len);
        }
        self.dirs.push(flags.has(Flags::DIR), live);
        if flags.has(Flags::DIR) {
            self.totals.push(Totals::default());
        }
        id
    }

    /// Bulk load: no totals and no categories until `finalize`.
    pub fn add(&mut self, e: NewEntry) -> EntryId {
        self.push(e.parent, e.name, e.size, e.alloc, e.mtime, e.flags)
    }

    /// Builds children, categories (2 passes: folder locations, then files) and totals.
    pub fn finalize(&mut self) {
        self.build_children();
        self.classify();
        self.sum_totals();
        self.shrink();
    }

    /// CSR of the live children of every entry; drops the children added since the last build.
    fn build_children(&mut self) {
        let n = self.parent.len();
        let dirs = self.totals.len();
        let mut start = vec![0u32; dirs + 1];
        // A live entry whose parent is not a folder is ignored (it is not listed nor summed).
        for id in 1..n {
            if self.is_live(id as u32) {
                if let Some(o) = self.dir_ord(self.parent[id]) {
                    start[o as usize + 1] += 1;
                }
            }
        }
        for i in 0..dirs {
            start[i + 1] += start[i];
        }
        let mut fill = start.clone();
        let mut list = vec![0u32; start[dirs] as usize];
        for id in 1..n {
            if self.is_live(id as u32) {
                if let Some(o) = self.dir_ord(self.parent[id]) {
                    list[fill[o as usize] as usize] = id as u32;
                    fill[o as usize] += 1;
                }
            }
        }
        self.csr_start = start;
        self.csr_list = list;
        self.csr_dirs = dirs;
        self.extra.clear();
    }

    /// Categories of every live entry: the location of each folder, then each file by its folder and name.
    fn classify(&mut self) {
        let n = self.parent.len();
        let mut loc: Vec<Option<Category>> = vec![None; self.totals.len()];
        // Lowercase names go through this one buffer: no allocation per name.
        let mut buf = String::new();
        for id in 0..n as u32 {
            if let (Some(o), true) = (self.dir_ord(id), self.is_live(id)) {
                let l = self.dir_loc(id, &mut buf);
                loc[o as usize] = l;
                self.set_cat(id as usize, l.unwrap_or(Category::Other));
            }
        }
        for id in 1..n as u32 {
            let i = id as usize;
            if self.dir_ord(i as u32).is_some() || !self.is_live(id) {
                continue;
            }
            let dl = self.dir_ord(self.parent[i]).and_then(|po| loc[po as usize]);
            let c = self.file_category(id, dl, &mut buf);
            self.set_cat(i, c);
        }
    }

    /// Folder totals from the files (their sizes and categories) and the children built by `build_children`.
    fn sum_totals(&mut self) {
        let n = self.parent.len();
        for t in self.totals.iter_mut() {
            *t = Totals::default();
        }
        for id in 1..n as u32 {
            let i = id as usize;
            if self.dir_ord(i as u32).is_some() || !self.is_live(id) || Flags(self.flags[i]).has(Flags::LINK_SECONDARY) {
                continue;
            }
            if let Some(po) = self.dir_ord(self.parent[i]) {
                let t = Totals::of_file(self.size_at(i), self.alloc[i], self.unit, self.cat_at(i));
                self.totals[po as usize].add(&t);
            }
        }
        // Totals bottom-up: BFS order from the root, then reverse.
        let mut order = vec![ROOT];
        let mut i = 0;
        while i < order.len() {
            let d = order[i];
            i += 1;
            let o = self.dir_ord(d).unwrap() as usize;
            let (s, e) = (self.csr_start[o] as usize, self.csr_start[o + 1] as usize);
            for k in s..e {
                let c = self.csr_list[k];
                if self.dir_ord(c).is_some() {
                    order.push(c);
                }
            }
        }
        for &d in order.iter().skip(1).rev() {
            let t = self.totals[self.dir_ord(d).unwrap() as usize].clone();
            if let Some(po) = self.dir_ord(self.parent[d as usize]) {
                self.totals[po as usize].add(&t);
            }
        }
    }

    fn shrink(&mut self) {
        self.parent.shrink_to_fit();
        self.size.shrink_to_fit();
        self.big.shrink_to_fit();
        self.alloc.shrink_to_fit();
        self.mtime.shrink_to_fit();
        self.flags.shrink_to_fit();
        self.cat.shrink_to_fit();
        self.name_off.shrink_to_fit();
        self.name_len.shrink_to_fit();
        self.low_len.shrink_to_fit();
        self.dirs.shrink();
        self.totals.shrink_to_fit();
        self.arena.shrink_to_fit();
        self.rec_first.shrink_to_fit();
        self.entry_rec.shrink_to_fit();
    }

    // ---- classification helpers ----

    /// Location category of a folder (from its path relative to the root). The lowercase segments go in `buf`,
    /// one after another (from `dir` up), each followed by a NUL, which no file name holds.
    fn dir_loc(&self, dir: EntryId, buf: &mut String) -> Option<Category> {
        buf.clear();
        let mut depth = 0;
        let mut cur = dir;
        while cur != ROOT && depth < MAX_DEPTH {
            self.push_lower(cur, buf);
            buf.push('\0');
            depth += 1;
            cur = self.parent[cur as usize];
        }
        let Some(text) = buf.strip_suffix('\0') else { return self.location(&[]) };
        let mut segs: Vec<&str> = Vec::with_capacity(depth);
        segs.extend(text.rsplit('\0'));
        self.location(&segs)
    }

    /// The location rules of this index's kind of volume (a Unix root or a drive).
    fn location(&self, segs: &[&str]) -> Option<Category> {
        if self.case_sensitive() {
            unix_location_category(segs)
        } else {
            location_category(segs)
        }
    }

    /// `buf`: scratch for the lowercase name.
    fn file_category(&self, id: EntryId, dir_loc: Option<Category>, buf: &mut String) -> Category {
        let low = self.lower_into(id, buf);
        let loc = if self.parent[id as usize] == ROOT { self.location(&[low]) } else { dir_loc };
        if loc == Some(Category::System) {
            return Category::System;
        }
        let ext = ext_of(low);
        if MODEL_EXTS.contains(&ext) {
            return Category::Models;
        }
        loc.unwrap_or_else(|| classify_ext(ext))
    }

    // ---- live mutations ----

    fn apply_up(&mut self, from_dir: EntryId, d: &Totals, add: bool) {
        let mut cur = from_dir;
        for _ in 0..MAX_DEPTH {
            if let Some(o) = self.dir_ord(cur) {
                if add {
                    self.totals[o as usize].add(d);
                } else {
                    self.totals[o as usize].sub(d);
                }
            }
            if cur == ROOT {
                break;
            }
            cur = self.parent[cur as usize];
        }
    }

    /// Live insert: classifies and keeps totals of every ancestor.
    pub fn insert(&mut self, e: NewEntry) -> EntryId {
        let id = self.push(e.parent, e.name, e.size, e.alloc, e.mtime, e.flags);
        self.extra.entry(e.parent).or_default().push(id);
        let mut buf = String::new();
        let c = if e.flags.has(Flags::DIR) {
            self.dir_loc(id, &mut buf).unwrap_or(Category::Other)
        } else {
            let dl = self.dir_loc(e.parent, &mut buf);
            self.file_category(id, dl, &mut buf)
        };
        self.set_cat(id as usize, c);
        if !e.flags.has(Flags::DIR) && !e.flags.has(Flags::LINK_SECONDARY) {
            self.apply_up(e.parent, &Totals::of_file(e.size, self.alloc[id as usize], self.unit, c), true);
        }
        self.change += 1;
        id
    }

    /// Marks the entry (and its subtree) as deleted and subtracts it from the ancestors.
    pub fn remove(&mut self, id: EntryId) {
        if id == ROOT || (id as usize) >= self.parent.len() || !self.is_live(id) {
            return;
        }
        let i = id as usize;
        let parent = self.parent[i];
        if self.dir_ord(i as u32).is_none() {
            if !self.flags(id).has(Flags::LINK_SECONDARY) {
                let t = Totals::of_file(self.size_at(i), self.alloc[i], self.unit, self.cat_at(i));
                self.apply_up(parent, &t, false);
            }
            self.flags[i] |= Flags::DELETED;
            self.tombstones += 1;
        } else {
            let t = self.totals[self.dir_ord(i as u32).unwrap() as usize].clone();
            self.apply_up(parent, &t, false);
            let mut stack = vec![id];
            while let Some(d) = stack.pop() {
                stack.extend(self.children(d));
                self.flags[d as usize] |= Flags::DELETED;
                self.tombstones += 1;
                if let Some(o) = self.dir_ord(d) {
                    self.totals[o as usize] = Totals::default();
                }
            }
        }
        self.change += 1;
    }

    pub fn update_size(&mut self, id: EntryId, size: u64, alloc: u64, mtime: i64) {
        if (id as usize) >= self.parent.len() || !self.is_live(id) {
            return;
        }
        let i = id as usize;
        if self.dir_ord(i as u32).is_none() && !self.flags(id).has(Flags::LINK_SECONDARY) {
            let c = self.cat_at(i);
            let parent = self.parent[i];
            self.apply_up(parent, &Totals::of_file(self.size_at(i), self.alloc[i], self.unit, c), false);
            self.apply_up(parent, &Totals::of_file(size, self.to_units(alloc), self.unit, c), true);
        }
        if self.dir_ord(i as u32).is_none() {
            self.set_size(id, size);
            self.alloc[i] = self.to_units(alloc);
        }
        self.mtime[i] = clamp_mtime(mtime);
        self.change += 1;
    }

    /// Renames and/or moves an entry; categories and totals follow.
    pub fn rename(&mut self, id: EntryId, new_parent: EntryId, new_name: &str) {
        if id == ROOT || (id as usize) >= self.parent.len() || !self.is_live(id) || !self.is_live(new_parent) {
            return;
        }
        if self.is_ancestor(id, new_parent) {
            return; // would move a folder into itself
        }
        let i = id as usize;
        let old_parent = self.parent[i];
        let is_dir = self.dir_ord(i as u32).is_some();
        let counted = !self.flags(id).has(Flags::LINK_SECONDARY);
        // Detach the old contribution.
        let moved_totals = if is_dir {
            Some(self.totals[self.dir_ord(i as u32).unwrap() as usize].clone())
        } else if counted {
            Some(Totals::of_file(self.size_at(i), self.alloc[i], self.unit, self.cat_at(i)))
        } else {
            None
        };
        if let Some(t) = &moved_totals {
            self.apply_up(old_parent, t, false);
        }
        // New name and its copy, if it needs one (appended to the arena; the old bytes stay as garbage until a
        // compaction).
        let old_copy = match self.cat[i] & NAME_BITS {
            NAME_COPY => self.name_len[i] as usize,
            NAME_COPY_LEN => self.low_len.get(&id).copied().unwrap_or(0) as usize,
            _ => 0,
        };
        self.dead_bytes += self.name_len[i] as usize + old_copy;
        let live = self.finalized();
        let at = append_name(&mut self.arena, new_name, live);
        self.name_off[i] = at.off;
        self.name_len[i] = at.len;
        self.cat[i] = (self.cat[i] & CAT_BITS) | at.state;
        if at.state == NAME_COPY_LEN {
            self.low_len.insert(id, at.low_len);
        } else {
            self.low_len.remove(&id);
        }
        if old_parent != new_parent {
            if let Some(v) = self.extra.get_mut(&old_parent) {
                v.retain(|&c| c != id);
            }
            self.parent[i] = new_parent;
            self.extra.entry(new_parent).or_default().push(id);
        }
        // Reclassify and re-attach.
        if is_dir {
            self.recompute_subtree(id);
            let t = self.totals[self.dir_ord(i as u32).unwrap() as usize].clone();
            self.apply_up(new_parent, &t, true);
        } else {
            let mut buf = String::new();
            let dl = self.dir_loc(new_parent, &mut buf);
            let c = self.file_category(id, dl, &mut buf);
            self.set_cat(i, c);
            if counted {
                self.apply_up(new_parent, &Totals::of_file(self.size_at(i), self.alloc[i], self.unit, c), true);
            }
        }
        self.change += 1;
    }

    /// Re-derives categories and totals of every folder under `top` (inclusive), not touching ancestors.
    fn recompute_subtree(&mut self, top: EntryId) {
        let mut dirs = vec![top];
        let mut k = 0;
        while k < dirs.len() {
            let d = dirs[k];
            k += 1;
            for c in self.children(d) {
                if self.dir_ord(c).is_some() {
                    dirs.push(c);
                }
            }
        }
        // `dirs` lists every folder after its parent.
        let mut buf = String::new();
        for &d in &dirs {
            let l = self.dir_loc(d, &mut buf);
            self.set_cat(d as usize, l.unwrap_or(Category::Other));
            let o = self.dir_ord(d).unwrap() as usize;
            self.totals[o] = Totals::default();
            for c in self.children(d) {
                let ci = c as usize;
                if self.dir_ord(ci as u32).is_none() {
                    let k = self.file_category(c, l, &mut buf);
                    self.set_cat(ci, k);
                }
            }
        }
        for &d in dirs.iter().rev() {
            let mut t = Totals::default();
            for c in self.children(d) {
                let ci = c as usize;
                if self.dir_ord(ci as u32).is_none() && !Flags(self.flags[ci]).has(Flags::LINK_SECONDARY) {
                    t.add(&Totals::of_file(self.size_at(ci), self.alloc[ci], self.unit, self.cat_at(ci)));
                }
            }
            let o = self.dir_ord(d).unwrap() as usize;
            self.totals[o].add(&t);
            if d != top {
                let sub = self.totals[o].clone();
                let po = self.dir_ord(self.parent[d as usize]).unwrap() as usize;
                self.totals[po].add(&sub);
            }
        }
    }

    /// Sets extra flag bits on an entry (e.g. `NO_ACCESS` discovered while scanning).
    pub fn add_flags(&mut self, id: EntryId, bits: u8) {
        if let Some(f) = self.flags.get_mut(id as usize) {
            *f |= bits;
        }
    }

    /// Makes a live file count in its folders' totals (`secondary` false: it is the leading hard link of its
    /// file) or stop counting (`true`: another name of the file counts).
    pub fn set_link_secondary(&mut self, id: EntryId, secondary: bool) {
        if (id as usize) >= self.parent.len() || !self.is_live(id) || self.is_dir(id) || self.flags(id).has(Flags::LINK_SECONDARY) == secondary {
            return;
        }
        let i = id as usize;
        let t = Totals::of_file(self.size_at(i), self.alloc[i], self.unit, self.cat_at(i));
        self.apply_up(self.parent[i], &t, !secondary);
        if secondary {
            self.flags[i] |= Flags::LINK_SECONDARY;
        } else {
            self.flags[i] &= !Flags::LINK_SECONDARY;
        }
        self.change += 1;
    }

    /// Replaces the hidden, system and reparse bits of an entry (the attributes NTFS keeps per file).
    pub fn set_attributes(&mut self, id: EntryId, bits: u8) {
        const ATTRS: u8 = Flags::HIDDEN | Flags::SYSTEM | Flags::REPARSE;
        if let Some(f) = self.flags.get_mut(id as usize) {
            *f = (*f & !ATTRS) | (bits & ATTRS);
        }
    }

    // ---- MFT record map ----

    /// Links an entry to its MFT record: a record has one entry per hard link, and the first live one set
    /// leads. An entry linked to another record before leaves it. Record numbers past `u32` are ignored.
    pub fn set_record(&mut self, id: EntryId, record: u64) {
        let Ok(r) = u32::try_from(record) else { return };
        if r == NO_LINK || id as usize >= self.parent.len() {
            return;
        }
        let i = id as usize;
        let old = self.entry_rec.get(i).copied().unwrap_or(NO_LINK);
        if old == r {
            return;
        }
        if old != NO_LINK {
            self.unlink_record(id, old);
        }
        let live = self.finalized();
        if self.entry_rec.len() <= i {
            let more = i + 1 - self.entry_rec.len();
            room(&mut self.entry_rec, more, live);
            self.entry_rec.resize(i + 1, NO_LINK);
        }
        self.entry_rec[i] = r;
        let ri = r as usize;
        if self.rec_first.len() <= ri {
            let more = ri + 1 - self.rec_first.len();
            room(&mut self.rec_first, more, live);
            self.rec_first.resize(ri + 1, NO_LINK);
        }
        // A record with no primary has no other links either (`unlink_record` promotes the next one).
        let first = self.rec_first[ri];
        if first == NO_LINK {
            self.rec_first[ri] = id;
            return;
        }
        // Removed links are dropped here; a removed primary gives its place to the oldest live link.
        let mut more = self.rec_more.remove(&r).unwrap_or_default();
        more.retain(|&e| self.is_live(e));
        if self.is_live(first) {
            more.push(id);
        } else if more.is_empty() {
            self.rec_first[ri] = id;
        } else {
            self.rec_first[ri] = more.remove(0);
            more.push(id);
        }
        if !more.is_empty() {
            self.rec_more.insert(r, more);
        }
    }

    fn unlink_record(&mut self, id: EntryId, r: u32) {
        let ri = r as usize;
        if self.rec_first.get(ri) == Some(&id) {
            // The next link (if any) becomes the primary.
            let next = self.rec_more.get_mut(&r).and_then(|m| (!m.is_empty()).then(|| m.remove(0)));
            self.rec_first[ri] = next.unwrap_or(NO_LINK);
        }
        if let Some(m) = self.rec_more.get_mut(&r) {
            m.retain(|&e| e != id);
            if m.is_empty() {
                self.rec_more.remove(&r);
            }
        }
    }

    /// Live entries of an MFT record, the primary link first; empty when unknown.
    pub fn entries_for_record(&self, record: u64) -> Vec<EntryId> {
        let Ok(r) = u32::try_from(record) else { return vec![] };
        let mut out = Vec::new();
        if let Some(&first) = self.rec_first.get(r as usize) {
            if first != NO_LINK && self.is_live(first) {
                out.push(first);
            }
        }
        if let Some(more) = self.rec_more.get(&r) {
            out.extend(more.iter().copied().filter(|&e| self.is_live(e)));
        }
        out
    }

    /// MFT record of an entry (`None` in walk mode or when never set).
    pub fn record_of(&self, id: EntryId) -> Option<u64> {
        self.entry_rec.get(id as usize).filter(|&&r| r != NO_LINK).map(|&r| r as u64)
    }

    /// First live entry of a record, without allocating (bulk load: every entry is live).
    fn first_entry_for_record(&self, record: u64) -> Option<EntryId> {
        let r = u32::try_from(record).ok()?;
        match self.rec_first.get(r as usize) {
            Some(&first) if first != NO_LINK && self.is_live(first) => Some(first),
            _ => self.rec_more.get(&r)?.iter().copied().find(|&e| self.is_live(e)),
        }
    }

    // ---- bulk load helpers (MFT reader, before `finalize`) ----

    /// Moves an entry added by `add` under another folder; `finalize` rebuilds children and totals.
    fn set_parent_bulk(&mut self, id: EntryId, parent: EntryId) {
        self.parent[id as usize] = parent;
    }

    /// Adds bytes to an entry added by `add` (extension records carry part of a file's streams).
    fn add_size_bulk(&mut self, id: EntryId, size: u64, alloc: u64) {
        let i = id as usize;
        let sum = self.size_at(i).saturating_add(size);
        self.set_size(id, sum);
        self.alloc[i] = self.alloc[i].saturating_add(self.to_units(alloc));
    }

    // ---- queries ----

    /// Number of slots: the root plus every entry ever added (tombstones included).
    pub fn len(&self) -> usize {
        self.parent.len()
    }
    pub fn is_empty(&self) -> bool {
        self.parent.is_empty()
    }
    pub fn is_live(&self, id: EntryId) -> bool {
        self.flags.get(id as usize).is_some_and(|f| f & Flags::DELETED == 0)
    }
    /// Counter bumped on every live mutation (insert, remove, update_size, rename).
    pub fn change_count(&self) -> u64 {
        self.change
    }
    /// Entries marked deleted since this index was built.
    pub fn tombstones(&self) -> usize {
        self.tombstones
    }
    /// Arena bytes `rename` left behind.
    pub fn dead_bytes(&self) -> usize {
        self.dead_bytes
    }
    /// Whether a quarter or more of the slots are tombstones, or of the arena is left-behind names: then a
    /// `compacted` copy is worth its moment of double memory.
    pub fn needs_compaction(&self) -> bool {
        (self.tombstones > 0 && self.tombstones * 4 >= self.len()) || (self.dead_bytes > 0 && self.dead_bytes * 4 >= self.arena.len())
    }
    /// The live entries only, as a reload would leave them (new ids, no tombstones, no left-behind names):
    /// `write_to` on a scoped thread into a pipe, read back by `read_from`. There is never a serialized copy in
    /// memory: the peak is the two indexes and `write_to`'s id map.
    pub fn compacted(&self) -> io::Result<Index> {
        let (reader, writer) = io::pipe()?;
        std::thread::scope(|s| {
            let wrote = s.spawn(move || {
                let mut w = io::BufWriter::with_capacity(1 << 20, writer);
                self.write_to(&mut w)?;
                w.flush()
            });
            let mut r = io::BufReader::with_capacity(1 << 20, reader);
            let read = Index::read_from(&mut r);
            // Dropped before waiting: a reader that stopped early must not leave the writer blocked on a full pipe.
            drop(r);
            let wrote = wrote.join().map_err(|_| io::Error::other("compaction writer panicked"))?;
            let idx = read?;
            wrote?;
            Ok(idx)
        })
    }
    pub fn root_name(&self) -> &str {
        &self.root_name
    }
    pub fn name(&self, id: EntryId) -> &str {
        let i = id as usize;
        let o = self.name_off[i] as usize;
        &self.arena[o..o + self.name_len[i] as usize]
    }
    /// Lowercase name (`to_lowercase`): borrowed from the arena, except for names lowercased on the fly
    /// (`NAME_FOLD`). Loops use `lower_into` or the `lower_*` comparisons instead.
    pub fn name_lower(&self, id: EntryId) -> Cow<'_, str> {
        let (s, e, fold) = self.lower_range(id);
        let src = &self.arena[s..e];
        if fold {
            Cow::Owned(src.to_ascii_lowercase())
        } else {
            Cow::Borrowed(src)
        }
    }
    /// The lowercase name: stored bytes, or the name ASCII-lowercased into `buf` (no allocation once `buf` has room).
    pub fn lower_into<'a>(&'a self, id: EntryId, buf: &'a mut String) -> &'a str {
        let (s, e, fold) = self.lower_range(id);
        let src = &self.arena[s..e];
        if !fold {
            return src;
        }
        buf.clear();
        buf.push_str(src);
        buf.make_ascii_lowercase();
        buf
    }
    /// For in-place scans (`fold::contains`): the bytes from the source of the lowercase name to the end of the
    /// arena, and the source's length. The lowercase name is `[..len]` with ASCII capitals lowercased; the bytes
    /// after it may be read by a scan, never matched.
    #[inline]
    pub(crate) fn lower_scan(&self, id: EntryId) -> (&[u8], usize) {
        let (s, e, _) = self.lower_range(id);
        (&self.arena.as_bytes()[s..], e - s)
    }
    // The comparisons below lowercase every source byte, whatever the state: exact for all of them (see `CAT_BITS`),
    // and with no branch on the state.
    /// The lowercase name is `low` (already lowercase); never allocates.
    #[inline]
    pub fn lower_eq(&self, id: EntryId, low: &str) -> bool {
        fold::eq_lowered(self.lower_src(id).0, low.as_bytes())
    }
    /// The lowercase name starts with `low` (already lowercase); never allocates.
    #[inline]
    pub fn lower_starts_with(&self, id: EntryId, low: &str) -> bool {
        let src = self.lower_src(id).0;
        let low = low.as_bytes();
        src.len() >= low.len() && fold::eq_lowered(&src[..low.len()], low)
    }
    /// The lowercase name ends with `low` (already lowercase); never allocates.
    #[inline]
    pub fn lower_ends_with(&self, id: EntryId, low: &str) -> bool {
        let src = self.lower_src(id).0;
        let low = low.as_bytes();
        src.len() >= low.len() && fold::eq_lowered(&src[src.len() - low.len()..], low)
    }
    /// == self.name_lower(a).cmp(&other.name_lower(b)), without allocating.
    pub fn cmp_lower(&self, a: EntryId, other: &Index, b: EntryId) -> Ordering {
        let (x, fx) = self.lower_src(a);
        let (y, fy) = other.lower_src(b);
        if !fx && !fy {
            return x.cmp(y);
        }
        // Sources that are not folded have no ASCII capitals: lowercasing every byte is the same.
        for (&p, &q) in x.iter().zip(y) {
            if p != q {
                let (p, q) = (p.to_ascii_lowercase(), q.to_ascii_lowercase());
                if p != q {
                    return p.cmp(&q);
                }
            }
        }
        x.len().cmp(&y.len())
    }
    pub fn parent(&self, id: EntryId) -> EntryId {
        self.parent[id as usize]
    }
    pub fn size(&self, id: EntryId) -> u64 {
        self.size_at(id as usize)
    }
    pub fn alloc(&self, id: EntryId) -> u64 {
        self.alloc_at(id as usize)
    }
    pub fn unit(&self) -> u64 {
        self.unit as u64
    }
    pub fn mtime(&self, id: EntryId) -> i64 {
        self.mtime[id as usize] as i64
    }
    pub fn flags(&self, id: EntryId) -> Flags {
        Flags(self.flags[id as usize])
    }
    pub fn is_dir(&self, id: EntryId) -> bool {
        self.flags.get(id as usize).is_some_and(|f| f & Flags::DIR != 0)
    }
    /// Files: by location/extension. Folders: the category of their location (usually `Other`).
    pub fn category(&self, id: EntryId) -> Category {
        self.cat_at(id as usize)
    }
    /// Lowercase extension without the dot; empty for folders, dotfiles without extension, or none. Borrowed
    /// when the extension has no capitals.
    pub fn ext(&self, id: EntryId) -> Cow<'_, str> {
        if self.is_dir(id) {
            return Cow::Borrowed("");
        }
        let (s, e, fold) = self.lower_range(id);
        let ext = ext_of(&self.arena[s..e]);
        if fold && ext.bytes().any(|b| b.is_ascii_uppercase()) {
            Cow::Owned(ext.to_ascii_lowercase())
        } else {
            Cow::Borrowed(ext)
        }
    }

    /// The separator of this index's paths: `/` for a Unix root (`/`, whose root name is empty, or `/home`),
    /// `\` for a drive (`C:`) or any other root.
    pub fn sep(&self) -> char {
        if self.root_name.is_empty() || self.root_name.starts_with('/') {
            '/'
        } else {
            '\\'
        }
    }

    /// Unix names are case sensitive (`a` and `A` are two files); Windows names are not.
    pub fn case_sensitive(&self) -> bool {
        self.sep() == '/'
    }

    /// True when `id`'s name is `name` as this file system compares names (exact on Unix, any case on
    /// Windows). `lower` is `name.to_lowercase()`, worked out once by the caller.
    pub fn name_is(&self, id: EntryId, name: &str, lower: &str) -> bool {
        if self.case_sensitive() {
            self.name(id) == name
        } else {
            self.lower_eq(id, lower)
        }
    }

    /// Root name joined with the names up to the entry, separated by `sep()`. The Unix root (empty root name)
    /// is `/` itself.
    pub fn path(&self, id: EntryId) -> String {
        let mut names: Vec<&str> = Vec::new();
        let mut cur = id;
        while cur != ROOT && names.len() < MAX_DEPTH {
            names.push(self.name(cur));
            cur = self.parent[cur as usize];
        }
        let sep = self.sep();
        let mut out = String::with_capacity(self.root_name.len() + 1 + names.iter().map(|n| n.len() + 1).sum::<usize>());
        out.push_str(&self.root_name);
        for n in names.iter().rev() {
            out.push(sep);
            out.push_str(n);
        }
        if out.is_empty() {
            out.push(sep);
        }
        out
    }

    /// Live children of a folder.
    pub fn children(&self, dir: EntryId) -> Vec<EntryId> {
        let Some(o) = self.dir_ord(dir).map(|o| o as usize) else { return vec![] };
        let mut out: Vec<EntryId> = Vec::new();
        if o < self.csr_dirs {
            let (s, e) = (self.csr_start[o] as usize, self.csr_start[o + 1] as usize);
            out.extend(self.csr_list[s..e].iter().copied().filter(|&c| self.parent[c as usize] == dir && self.is_live(c)));
        }
        if let Some(extra) = self.extra.get(&dir) {
            let seen: HashSet<EntryId> = if out.is_empty() { HashSet::new() } else { out.iter().copied().collect() };
            for &c in extra {
                if self.parent[c as usize] == dir && self.is_live(c) && !seen.contains(&c) {
                    out.push(c);
                }
            }
        }
        out
    }

    pub fn find_child(&self, dir: EntryId, name: &str) -> Option<EntryId> {
        let q = name.to_lowercase();
        self.children(dir).into_iter().find(|&c| self.name_is(c, name, &q))
    }

    /// Resolves `root_name\a\b`. Windows roots: any case, `/` or `\`. Unix roots (`/home/a/b`): the exact
    /// names and `/` only (a `\` is part of a Unix name). Both: optional trailing separator.
    pub fn find_path(&self, path: &str) -> Option<EntryId> {
        if self.case_sensitive() {
            let rest = path.strip_prefix(self.root_name.as_str())?;
            if !rest.is_empty() && !rest.starts_with('/') {
                return None;
            }
            let mut cur = ROOT;
            for part in rest.split('/').filter(|p| !p.is_empty()) {
                cur = self.children(cur).into_iter().find(|&c| self.name(c) == part)?;
            }
            return Some(cur);
        }
        let norm = path.replace('/', "\\");
        let norm = norm.trim_end_matches('\\');
        let root = self.root_name.to_lowercase();
        let lower = norm.to_lowercase();
        let rest = lower.strip_prefix(&root)?;
        if rest.is_empty() {
            return Some(ROOT);
        }
        let rest = rest.strip_prefix('\\')?;
        let mut cur = ROOT;
        for part in rest.split('\\').filter(|p| !p.is_empty()) {
            cur = self.children(cur).into_iter().find(|&c| self.lower_eq(c, part))?;
        }
        Some(cur)
    }

    pub fn subtree(&self, dir: EntryId) -> DirTotals {
        match self.dir_ord(dir) {
            Some(o) => self.totals[o as usize].view(self.unit),
            None => DirTotals::default(),
        }
    }

    /// `subtree(dir).size` without building the whole view: what the size filter reads for every folder.
    pub fn subtree_size(&self, dir: EntryId) -> u64 {
        self.dir_ord(dir).map_or(0, |o| self.totals[o as usize].size)
    }

    /// The first 8 bytes of the lowercase name, big-endian and zero-padded. Two of these order names like
    /// `cmp_lower` does as far as they reach (names never hold a NUL), so a sort breaks most ties on them and
    /// calls `cmp_lower` only when they are equal.
    pub fn lower_key8(&self, id: EntryId) -> u64 {
        let (src, _) = self.lower_src(id);
        let mut k = [0u8; 8];
        for (d, &s) in k.iter_mut().zip(src) {
            *d = s.to_ascii_lowercase();
        }
        u64::from_be_bytes(k)
    }

    /// `subtree(dir).alloc` without building the whole view: what sorts and weights read for every folder.
    pub fn subtree_alloc(&self, dir: EntryId) -> u64 {
        match self.dir_ord(dir) {
            Some(o) => {
                let by_cat = self.totals[o as usize].by_cat;
                by_cat.iter().map(|&u| u as u64).sum::<u64>() * self.unit as u64
            }
            None => 0,
        }
    }

    /// True when `anc` is `id` itself or one of its ancestors.
    pub fn is_ancestor(&self, anc: EntryId, id: EntryId) -> bool {
        let mut cur = id;
        for _ in 0..MAX_DEPTH {
            if cur == anc {
                return true;
            }
            if cur == ROOT {
                return false;
            }
            cur = self.parent[cur as usize];
        }
        false
    }

    /// Approximate heap usage (capacities of every column, arena, CSR and the extra map).
    pub fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        self.parent.capacity() * 4
            + self.size.capacity() * 4
            + self.big.capacity() * (size_of::<(EntryId, u64)>() + 1)
            + self.alloc.capacity() * 4
            + self.mtime.capacity() * 4
            + self.flags.capacity()
            + self.cat.capacity()
            + self.name_off.capacity() * 4
            + self.name_len.capacity() * 2
            + self.low_len.capacity() * (size_of::<(EntryId, u16)>() + 1)
            + self.dirs.heap_bytes()
            + self.totals.capacity() * size_of::<Totals>()
            + self.arena.capacity()
            + self.csr_start.capacity() * 4
            + self.csr_list.capacity() * 4
            + self.extra.capacity() * (size_of::<(EntryId, Vec<EntryId>)>() + 1)
            + self.extra.values().map(|v| v.capacity() * 4).sum::<usize>()
            + self.rec_first.capacity() * 4
            + self.entry_rec.capacity() * 4
            + self.rec_more.capacity() * (size_of::<(u32, Vec<EntryId>)>() + 1)
            + self.rec_more.values().map(|v| v.capacity() * 4).sum::<usize>()
            + self.root_name.capacity()
    }

    // ---- saved form ----

    /// Writes the index without its tombstones: the live entries keep their order and get new ids
    /// (0, 1, 2…). Streams column by column; the only extra memory is the old→new id map.
    ///
    /// Layout (little endian): root name (u32 length + UTF-8), entry count `n` (u64), bytes of all names
    /// (u64), bytes the arena will take with the lowercase copies (u64, a reservation hint), whether there
    /// is a record map (u8), the allocation unit in bytes (u32, never 0); then `n` of each: parent (u32), size (u64), alloc (u32, in units), mtime (u32, unix seconds), flags, category
    /// (u8, without the name state bits), name length (u16); then the names one after the other; then, with a
    /// record map, the MFT record of each entry (u32, `u32::MAX` for none). Children, folder totals, the
    /// lowercase copies and the name states are rebuilt when reading.
    pub fn write_to(&self, w: &mut impl Write) -> io::Result<()> {
        let total = self.len();
        let mut map = vec![NO_LINK; total];
        let mut n = 0u32;
        for (id, m) in map.iter_mut().enumerate() {
            if self.is_live(id as EntryId) {
                *m = n;
                n += 1;
            }
        }
        let live = || (0..total).filter(|&i| map[i] != NO_LINK);
        let names_len: u64 = live().map(|i| self.name_len[i] as u64).sum();
        let arena_len: u64 = live().map(|i| self.name_len[i] as u64 + self.copy_len(i as EntryId) as u64).sum();
        let has_records = live().any(|i| self.entry_rec.get(i).is_some_and(|&r| r != NO_LINK));

        w.write_all(&(self.root_name.len() as u32).to_le_bytes())?;
        w.write_all(self.root_name.as_bytes())?;
        w.write_all(&(n as u64).to_le_bytes())?;
        w.write_all(&names_len.to_le_bytes())?;
        w.write_all(&arena_len.to_le_bytes())?;
        w.write_all(&[has_records as u8])?;
        w.write_all(&self.unit.to_le_bytes())?;

        let mut buf = Vec::with_capacity(IO_CHUNK + 16);
        // A live entry under a removed folder cannot happen (removals take the subtree); it would go under the root.
        put_col(w, &mut buf, live().map(|i| match map[self.parent[i] as usize] { NO_LINK => ROOT, p => p }.to_le_bytes()))?;
        put_col(w, &mut buf, live().map(|i| self.size_at(i).to_le_bytes()))?;
        put_col(w, &mut buf, live().map(|i| self.alloc[i].to_le_bytes()))?;
        put_col(w, &mut buf, live().map(|i| self.mtime[i].to_le_bytes()))?;
        put_col(w, &mut buf, live().map(|i| [self.flags[i] & !Flags::DELETED]))?;
        put_col(w, &mut buf, live().map(|i| [self.cat[i] & CAT_BITS]))?;
        put_col(w, &mut buf, live().map(|i| self.name_len[i].to_le_bytes()))?;
        for i in live() {
            buf.extend_from_slice(self.name(i as EntryId).as_bytes());
            if buf.len() >= IO_CHUNK {
                w.write_all(&buf)?;
                buf.clear();
            }
        }
        w.write_all(&buf)?;
        if has_records {
            put_col(w, &mut buf, live().map(|i| self.entry_rec.get(i).copied().unwrap_or(NO_LINK).to_le_bytes()))?;
        }
        Ok(())
    }

    /// Reads an index written by `write_to`: every entry live, children and folder totals rebuilt (the
    /// categories are the saved ones), each name's lowercase copy (when it needs one) written right after it,
    /// the MFT record map rebuilt (each record's first entry leads). Garbage
    /// gives an `Err`, never a panic; counts are checked before anything big is reserved, and a reservation
    /// that does not fit fails cleanly.
    pub fn read_from(r: &mut impl Read) -> io::Result<Self> {
        let root_len = get_u32(r)?;
        if root_len > MAX_ROOT_NAME {
            return Err(bad_data("root name too long"));
        }
        let mut root = vec![0u8; root_len as usize];
        r.read_exact(&mut root)?;
        let root_name = String::from_utf8(root).map_err(|_| bad_data("root name is not UTF-8"))?;
        let n = get_u64(r)?;
        let names_len = get_u64(r)?;
        let arena_len = get_u64(r)?;
        let has_records = match get_u8(r)? {
            0 => false,
            1 => true,
            _ => return Err(bad_data("record map flag")),
        };
        let unit = get_u32(r)?;
        if unit == 0 {
            return Err(bad_data("allocation unit is zero"));
        }
        // Ids and arena offsets are u32.
        if n == 0 || n >= NO_LINK as u64 || names_len > u32::MAX as u64 || arena_len > u32::MAX as u64 || names_len > arena_len {
            return Err(bad_data("counts out of range"));
        }
        let n = n as usize;

        let parent = get_col(r, n, u32::from_le_bytes)?;
        if parent.first() != Some(&ROOT) || parent.iter().any(|&p| p as usize >= n) {
            return Err(bad_data("parent out of range"));
        }
        let big = std::cell::RefCell::new(HashMap::new());
        let at = std::cell::Cell::new(0u32);
        let size = get_col(r, n, |b: [u8; 8]| {
            let s = u64::from_le_bytes(b);
            let id = at.get();
            at.set(id.wrapping_add(1));
            match u32::try_from(s) {
                Ok(v) if v != BIG => v,
                _ => {
                    big.borrow_mut().insert(id, s);
                    BIG
                }
            }
        })?;
        let big = big.into_inner();
        let alloc = get_col(r, n, u32::from_le_bytes)?;
        let mtime = get_col(r, n, u32::from_le_bytes)?;
        let flags = get_col(r, n, |b: [u8; 1]| b[0] & !Flags::DELETED)?;
        if flags[0] & Flags::DIR == 0 {
            return Err(bad_data("the root is not a folder"));
        }
        // The name state bits are rebuilt below, from the names.
        let mut cat = get_col(r, n, |b: [u8; 1]| b[0] & CAT_BITS)?;
        let name_len = get_col(r, n, u16::from_le_bytes)?;
        if name_len.iter().map(|&l| l as u64).sum::<u64>() != names_len {
            return Err(bad_data("name lengths"));
        }

        // Each name as saved, followed by its lowercase copy when it needs one. The names are read through a
        // chunk buffer: a name (at most `u16::MAX` bytes) always fits in one.
        let mut arena = String::new();
        arena.try_reserve_exact(arena_len as usize).map_err(|_| bad_data("names too large"))?;
        let mut name_off = Vec::with_capacity(n);
        let mut low_len = HashMap::new();
        let mut chunk = vec![0u8; IO_CHUNK];
        let (mut pos, mut have, mut left) = (0usize, 0usize, names_len as usize);
        for (i, &len) in name_len.iter().enumerate() {
            let len = len as usize;
            if have - pos < len {
                chunk.copy_within(pos..have, 0);
                have -= pos;
                pos = 0;
                let more = (chunk.len() - have).min(left);
                r.read_exact(&mut chunk[have..have + more])?;
                have += more;
                left -= more;
                if have < len {
                    return Err(bad_data("name lengths"));
                }
            }
            let name = std::str::from_utf8(&chunk[pos..pos + len]).map_err(|_| bad_data("name is not UTF-8"))?;
            pos += len;
            let at = append_name(&mut arena, name, false);
            if arena.len() > u32::MAX as usize {
                return Err(bad_data("names too large"));
            }
            name_off.push(at.off);
            cat[i] |= at.state;
            if at.state == NAME_COPY_LEN {
                low_len.insert(i as EntryId, at.low_len);
            }
        }
        drop(chunk);

        let entry_rec = if has_records { get_col(r, n, u32::from_le_bytes)? } else { Vec::new() };
        let dirs = DirRank::from_flags(&flags);
        let folders = dirs.ones;
        let mut idx = Index {
            unit,
            root_name,
            parent,
            size,
            big,
            alloc,
            mtime,
            flags,
            cat,
            name_off,
            name_len,
            low_len,
            dirs,
            totals: vec![Totals::default(); folders as usize],
            arena,
            csr_dirs: 0,
            csr_start: vec![],
            csr_list: vec![],
            extra: HashMap::new(),
            change: 0,
            tombstones: 0,
            dead_bytes: 0,
            rec_first: vec![],
            rec_more: HashMap::new(),
            entry_rec,
        };
        idx.rebuild_records()?;
        idx.build_children();
        idx.sum_totals();
        idx.shrink();
        Ok(idx)
    }

    /// Record → entries from `entry_rec` (every entry live): each record's first entry leads.
    fn rebuild_records(&mut self) -> io::Result<()> {
        let Some(max) = self.entry_rec.iter().copied().filter(|&r| r != NO_LINK).max() else {
            self.entry_rec = Vec::new();
            return Ok(());
        };
        let mut first: Vec<u32> = Vec::new();
        first.try_reserve_exact(max as usize + 1).map_err(|_| bad_data("record numbers too large"))?;
        first.resize(max as usize + 1, NO_LINK);
        for (id, &r) in self.entry_rec.iter().enumerate() {
            if r == NO_LINK {
                continue;
            }
            match first[r as usize] {
                NO_LINK => first[r as usize] = id as u32,
                _ => self.rec_more.entry(r).or_default().push(id as u32),
            }
        }
        self.rec_first = first;
        Ok(())
    }
}

/// `ext_of` over the bytes of a lowercase name.
pub(crate) fn ext_of_bytes(low: &[u8]) -> &[u8] {
    match memchr::memrchr(b'.', low) {
        Some(p) if p > 0 => &low[p + 1..],
        _ => &[],
    }
}

/// Extension of a lowercase name: text after the last dot (a leading dot alone is not an extension).
pub(crate) fn ext_of(low: &str) -> &str {
    match low.rfind('.') {
        Some(p) if p > 0 => &low[p + 1..],
        _ => "",
    }
}

pub(crate) mod fold;
pub mod mft;
pub mod reconcile;
pub mod snapshot;
pub mod walk;
#[cfg_attr(not(windows), path = "watch_linux.rs")]
pub mod watch;

#[cfg(test)]
mod tests;
