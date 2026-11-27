//! NTFS: pure parsing of the boot sector, data runlists and MFT FILE records, plus the `$MFT` reader.
//!
//! No I/O and no `unsafe` in the parsers: every read is bounds-checked, so garbage input gives an `Err`,
//! never a panic. `reader` is the full `$MFT` pass over any `Read + Seek` source, and `live` opens a real
//! volume (admin) as such a source.
use std::{fmt, io};

mod boot;
#[cfg(windows)]
pub mod live;
mod reader;
mod record;
mod runlist;
#[cfg(windows)]
pub mod usn;
/// Linux has no NTFS fast mode: only the journal position a saved index carries (always `None` there).
#[cfg(not(windows))]
pub mod usn {
    /// Where the journal stands: its instance and the USN its next record will get.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct JournalState {
        pub journal_id: u64,
        pub next_usn: i64,
    }
}
#[cfg(test)]
pub(crate) mod testkit;

pub use boot::{parse_boot, NtfsGeometry};
pub use reader::{mft_index_from_records, scan_mft, MftMeta, ROOT_RECORD};
pub(crate) use reader::{entry_flags, BADCLUS_RECORD};
#[cfg(windows)]
pub(crate) use reader::read_runs;
pub use record::{has_raw_fixups, parse_attr_list, parse_record, parse_record_fixed, DataRuns, FileName, ListRuns, RawRecord};
pub use runlist::{decode_runlist, Extent};

#[derive(Debug)]
pub enum MftError {
    /// Not an NTFS boot sector, or its geometry is out of range.
    BadBoot,
    /// Missing signature: `0x55AA` at the end of the boot sector, or `FILE` at the start of a record.
    BadSignature,
    /// The update sequence array does not match the end of every protected stride (torn write or garbage).
    BadFixup,
    /// A structure claims more bytes than there are.
    Truncated,
    /// Malformed mapping pairs (data runs).
    BadRunlist,
    Io(io::Error),
}

impl fmt::Display for MftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MftError::BadBoot => f.write_str("not an NTFS boot sector"),
            MftError::BadSignature => f.write_str("bad NTFS signature"),
            MftError::BadFixup => f.write_str("bad update sequence (fixup) in MFT record"),
            MftError::Truncated => f.write_str("truncated NTFS structure"),
            MftError::BadRunlist => f.write_str("malformed NTFS runlist"),
            MftError::Io(e) => write!(f, "I/O error: {e}"),
        }
    }
}

impl std::error::Error for MftError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MftError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for MftError {
    fn from(e: io::Error) -> Self {
        MftError::Io(e)
    }
}
