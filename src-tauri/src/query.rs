//! Query language (Spanish keywords) and per-entry matching.
//!
//! `parse` never fails: whatever it does not understand becomes a plain term. All text is lowercased
//! with `to_lowercase` (Unicode) and compared against the index's lowercase names.
use crate::index::fold::{self, Needle};
use crate::index::{ext_of_bytes, EntryId, Index, ROOT};
use crate::model::Category;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    /// Unix seconds.
    pub now: i64,
    /// Local offset from UTC (negative west of Greenwich).
    pub utc_offset_secs: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Any,
    Files,
    Folders,
}

#[derive(Clone, Debug)]
pub struct Query {
    /// Substrings of the name (lowercase).
    pub(crate) terms: Vec<String>,
    /// Substrings of the name that must not appear.
    pub(crate) excludes: Vec<String>,
    /// Quoted phrases, substrings of the name.
    pub(crate) phrases: Vec<String>,
    /// Wildcard patterns (`*`, `?`) matched against the whole name.
    pub(crate) globs: Vec<String>,
    /// Terms containing `\`: substrings of the full lowercase path (matched walking up the parents, `PathTerm`).
    pub(crate) path_terms: Vec<String>,
    pub(crate) exts: Vec<String>,
    pub(crate) cats: Vec<Category>,
    pub(crate) min_size: Option<u64>,
    pub(crate) max_size: Option<u64>,
    /// `en:` values (lowercase): a folder name or an absolute path.
    pub(crate) under: Vec<String>,
    /// Inclusive lower bound on mtime (unix seconds).
    pub(crate) after: Option<i64>,
    /// Exclusive upper bound on mtime.
    pub(crate) before: Option<i64>,
    pub(crate) kind: Kind,
    /// `terms` and `phrases`, and `excludes`, prepared for the in-place scan.
    name_f: Vec<Needle>,
    excl_f: Vec<Needle>,
}

/// `en:` resolved against an index.
pub(crate) enum Under {
    /// Some strict ancestor folder has this lowercase name.
    Name(String),
    /// This folder is a strict ancestor (`None`: path not found, nothing matches).
    Dir(Option<EntryId>),
}

/// The parts of a query that depend on the index (`Query::resolve`), worked out once per search.
pub(crate) struct Resolved {
    pub(crate) under: Vec<Under>,
    /// The root name, lowercase, split at '\' ("C:" → ["c:"]; walk roots have several parts).
    root_parts: Vec<String>,
    paths: Vec<PathTerm>,
}

/// A term with `\`, matched without building paths: the full lowercase path is the root's parts and then the
/// lowercase names down to the entry, joined by '\', and no part holds a '\', so the term is in it exactly when
/// some part ends with `segs[0]`, the next ones are `segs[1..m-1]` whole, and the one after starts with `segs[m-1]`.
struct PathTerm {
    /// The term split at '\' (m ≥ 2 segments, maybe empty).
    segs: Vec<String>,
    /// The lowercase root name contains the term: every entry matches.
    in_root: bool,
}

const DAY: i64 = 86_400;

// ---------------------------------------------------------------- parsing

struct Token {
    text: String,
    /// Char index (in `text`) of the first double quote, if any.
    quote_at: Option<usize>,
}

fn tokenize(input: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_chars = 0usize;
    let mut quote_at = None;
    let mut in_q = false;
    let mut has = false;
    for c in input.chars() {
        if c == '"' {
            if quote_at.is_none() {
                quote_at = Some(cur_chars);
            }
            in_q = !in_q;
            has = true;
        } else if c.is_whitespace() && !in_q {
            if has {
                out.push(Token { text: std::mem::take(&mut cur), quote_at: quote_at.take() });
                cur_chars = 0;
                has = false;
            }
        } else {
            cur.push(c);
            cur_chars += 1;
            has = true;
        }
    }
    if has {
        out.push(Token { text: cur, quote_at });
    }
    out
}

fn category_of(v: &str) -> Option<Category> {
    Some(match v {
        "video" | "audio" => Category::Video,
        "imagenes" | "imágenes" => Category::Images,
        "documentos" | "docs" => Category::Docs,
        "desarrollo" | "codigo" | "código" => Category::Dev,
        "modelos" | "ia" => Category::Models,
        "apps" | "programas" => Category::Apps,
        "datos" => Category::AppData,
        "comprimidos" => Category::Archives,
        "sistema" => Category::System,
        "otros" => Category::Other,
        _ => return None,
    })
}

/// `1.5gb`, `1,5gb`, `10mb`, `512` (bytes). 1024-based.
fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase().replace(',', ".");
    let split = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    if num.is_empty() || num == "." {
        return None;
    }
    let mult: f64 = match unit.trim() {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => 1048576.0,
        "g" | "gb" => 1073741824.0,
        "t" | "tb" => 1099511627776.0,
        _ => return None,
    };
    let v: f64 = num.parse().ok()?;
    Some((v * mult).round() as u64)
}

/// Applies `>X`, `>=X`, `<X`, `<=X`, `A..B`, `A..`, `..B` or a bare size (exact) to the query.
fn apply_size_spec(q: &mut Query, spec: &str) -> bool {
    let spec = spec.trim();
    if let Some((a, b)) = spec.split_once("..") {
        let lo = if a.trim().is_empty() { None } else { Some(parse_size(a)) };
        let hi = if b.trim().is_empty() { None } else { Some(parse_size(b)) };
        if lo.is_none() && hi.is_none() || matches!(lo, Some(None)) || matches!(hi, Some(None)) {
            return false;
        }
        if let Some(Some(v)) = lo {
            q.min_size = Some(q.min_size.map_or(v, |m| m.max(v)));
        }
        if let Some(Some(v)) = hi {
            q.max_size = Some(q.max_size.map_or(v, |m| m.min(v)));
        }
        return true;
    }
    let (op, rest) = match spec.as_bytes().first() {
        Some(b'>') => ('>', &spec[1..]),
        Some(b'<') => ('<', &spec[1..]),
        _ => ('=', spec),
    };
    let rest = rest.strip_prefix('=').unwrap_or(rest);
    let Some(v) = parse_size(rest) else { return false };
    if op != '<' {
        q.min_size = Some(q.min_size.map_or(v, |m| m.max(v)));
    }
    if op != '>' {
        q.max_size = Some(q.max_size.map_or(v, |m| m.min(v)));
    }
    true
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Local midnight (as unix seconds) of `YYYY-MM-DD`.
fn parse_date(s: &str, clock: &Clock) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d) * DAY - clock.utc_offset_secs as i64)
}

fn local_midnight(clock: &Clock) -> i64 {
    let off = clock.utc_offset_secs as i64;
    (clock.now + off).div_euclid(DAY) * DAY - off
}

/// `fecha:` value.
fn apply_date_spec(q: &mut Query, v: &str, clock: &Clock) -> bool {
    let v = v.to_lowercase();
    match v.as_str() {
        "hoy" => q.after = Some(local_midnight(clock)),
        "semana" => q.after = Some(clock.now - 7 * DAY),
        "mes" => q.after = Some(clock.now - 30 * DAY),
        "año" | "ano" => q.after = Some(clock.now - 365 * DAY),
        _ => {
            if let Some(t) = parse_date(&v, clock) {
                q.after = Some(t);
                q.before = Some(t + DAY);
            } else if let Some(t) = v.strip_prefix('>').and_then(|d| parse_date(d, clock)) {
                q.after = Some(t);
            } else if let Some(t) = v.strip_prefix('<').and_then(|d| parse_date(d, clock)) {
                q.before = Some(t);
            } else {
                return false;
            }
        }
    }
    true
}

impl Query {
    fn blank() -> Query {
        Query {
            terms: vec![],
            excludes: vec![],
            phrases: vec![],
            globs: vec![],
            path_terms: vec![],
            exts: vec![],
            cats: vec![],
            min_size: None,
            max_size: None,
            under: vec![],
            after: None,
            before: None,
            kind: Kind::Any,
            name_f: vec![],
            excl_f: vec![],
        }
    }

    fn add_plain(&mut self, lower: String) {
        if lower.is_empty() {
            return;
        }
        if lower.contains('*') || lower.contains('?') {
            self.globs.push(lower);
        } else if lower.contains('\\') {
            self.path_terms.push(lower);
        } else {
            self.terms.push(lower);
        }
    }

    fn compile(&mut self) {
        self.name_f = self.terms.iter().chain(self.phrases.iter()).map(|t| Needle::new(t)).collect();
        self.excl_f = self.excludes.iter().map(|t| Needle::new(t)).collect();
    }

    /// True when some term is excluded (`-foo`).
    pub fn has_excludes(&self) -> bool {
        !self.excludes.is_empty()
    }

    /// True when nothing positive was asked (only excludes, or nothing at all): such a query returns nothing.
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
            && self.phrases.is_empty()
            && self.globs.is_empty()
            && self.path_terms.is_empty()
            && self.exts.is_empty()
            && self.cats.is_empty()
            && self.min_size.is_none()
            && self.max_size.is_none()
            && self.under.is_empty()
            && self.after.is_none()
            && self.before.is_none()
            && self.kind == Kind::Any
    }
}

pub fn parse(input: &str, clock: &Clock) -> Query {
    let mut q = Query::blank();
    for tok in tokenize(input) {
        let t = tok.text.as_str();
        // "a phrase" and -"a phrase"
        match tok.quote_at {
            Some(0) => {
                let p = t.to_lowercase();
                if !p.is_empty() {
                    q.phrases.push(p);
                }
                continue;
            }
            Some(1) if t.starts_with('-') => {
                let p = t[1..].to_lowercase();
                if !p.is_empty() {
                    q.excludes.push(p);
                }
                continue;
            }
            _ => {}
        }
        if t.is_empty() {
            continue;
        }
        if let Some(rest) = t.strip_prefix('-') {
            if !rest.is_empty() {
                q.excludes.push(rest.to_lowercase());
                continue;
            }
        }
        // Bare size or date comparison.
        if t.starts_with('>') || t.starts_with('<') {
            let body = t[1..].strip_prefix('=').unwrap_or(&t[1..]);
            if let Some(d) = parse_date(body, clock) {
                if t.starts_with('>') {
                    q.after = Some(d);
                } else {
                    q.before = Some(d);
                }
                continue;
            }
            if apply_size_spec(&mut q, t) {
                continue;
            }
        }
        if let Some((key, val)) = t.split_once(':') {
            let key_l = key.to_lowercase();
            let val_l = val.trim().to_lowercase();
            let ok = match key_l.as_str() {
                "ext" if !val_l.is_empty() => {
                    q.exts.extend(val_l.split([';', ',', ' ']).map(|e| e.trim_start_matches('.')).filter(|e| !e.is_empty()).map(String::from));
                    true
                }
                "tipo" => match category_of(&val_l) {
                    Some(c) => {
                        if !q.cats.contains(&c) {
                            q.cats.push(c);
                        }
                        true
                    }
                    None => false,
                },
                "en" if !val_l.is_empty() => {
                    q.under.push(val_l.trim_end_matches(['\\', '/']).to_string());
                    true
                }
                "fecha" => apply_date_spec(&mut q, &val_l, clock),
                "tamaño" | "tamano" => apply_size_spec(&mut q, &val_l),
                "carpeta" | "carpetas" | "archivo" | "archivos" => {
                    q.kind = if key_l.starts_with("carpeta") { Kind::Folders } else { Kind::Files };
                    q.add_plain(val_l.clone());
                    true
                }
                _ => false,
            };
            if ok {
                continue;
            }
        }
        q.add_plain(t.to_lowercase());
    }
    q.compile();
    q
}

// ---------------------------------------------------------------- matching

/// Wildcard match of a lowercase pattern over UTF-8 name bytes, ASCII capitals folded: `*` any run, `?` one char.
fn glob_match(p: &[u8], t: &[u8]) -> bool {
    let char_len = |b: u8| if b < 0x80 { 1 } else if b >= 0xF0 { 4 } else if b >= 0xE0 { 3 } else { 2 };
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && p[pi] == b'*' {
            star = Some((pi, ti));
            pi += 1;
        } else if pi < p.len() && p[pi] == b'?' {
            pi += 1;
            ti = (ti + char_len(t[ti])).min(t.len());
        } else if pi < p.len() && p[pi] == t[ti].to_ascii_lowercase() {
            pi += 1;
            ti += 1;
        } else if let Some((sp, st)) = star {
            let nt = (st + char_len(t[st])).min(t.len());
            star = Some((sp, nt));
            pi = sp + 1;
            ti = nt;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// Logical size for files, subtree size for folders.
fn entry_size(idx: &Index, id: EntryId) -> u64 {
    if idx.is_dir(id) {
        idx.subtree(id).size
    } else {
        idx.size(id)
    }
}

/// Some entry on the way up from `id` (itself included, the root not) starts with the term's last segment and has
/// the rest of the term right above it (`above_ends_term`). The same walk as `en:`: no path is built.
fn path_term_matches(idx: &Index, id: EntryId, t: &PathTerm, root_parts: &[String]) -> bool {
    if t.in_root {
        return true;
    }
    let Some((last, rest)) = t.segs.split_last() else { return true };
    let mut a = id;
    for _ in 0..4096 {
        if a == ROOT {
            return false;
        }
        if idx.lower_starts_with(a, last) && above_ends_term(idx, a, rest, root_parts) {
            return true;
        }
        a = idx.parent(a);
    }
    false
}

/// The parts of the path right above entry `a`, read upward (its ancestors' lowercase names, then the root's
/// parts from the last), are `segs` from the last one back: whole, except the farthest (`segs[0]`), which only
/// ends its part. False when the path has too few parts above `a`.
fn above_ends_term(idx: &Index, a: EntryId, segs: &[String], root_parts: &[String]) -> bool {
    // The entry last compared; ROOT once the root's parts are being read (`part` of them are left).
    let mut cur = a;
    let mut part = root_parts.len();
    for (k, seg) in segs.iter().rev().enumerate() {
        let farthest = k + 1 == segs.len();
        if cur != ROOT {
            cur = idx.parent(cur);
        }
        let ok = if cur != ROOT {
            if farthest {
                idx.lower_ends_with(cur, seg)
            } else {
                idx.lower_eq(cur, seg)
            }
        } else if part > 0 {
            part -= 1;
            let p = &root_parts[part];
            if farthest {
                p.ends_with(seg.as_str())
            } else {
                p == seg
            }
        } else {
            false
        };
        if !ok {
            return false;
        }
    }
    true
}

impl Query {
    pub(crate) fn resolve(&self, idx: &Index) -> Resolved {
        let under = self
            .under
            .iter()
            .map(|u| {
                if u.contains(':') || u.starts_with('\\') {
                    Under::Dir(idx.find_path(u))
                } else {
                    Under::Name(u.clone())
                }
            })
            .collect();
        let root = idx.root_name().to_lowercase();
        let paths = self.path_terms.iter().map(|t| PathTerm { segs: t.split('\\').map(String::from).collect(), in_root: root.contains(t.as_str()) }).collect();
        Resolved { under, root_parts: root.split('\\').map(String::from).collect(), paths }
    }

    /// Full test of one entry. Resolves `en:` paths on every call: use `search` for bulk work.
    pub fn matches(&self, idx: &Index, id: EntryId) -> bool {
        self.matches_with(idx, id, &self.resolve(idx), &mut String::new())
    }

    /// The 0.1 matcher of path terms, which builds the entry's whole lowercase path: the oracle for the walk up.
    #[cfg(test)]
    fn path_terms_by_full_path(&self, idx: &Index, id: EntryId) -> bool {
        let path = idx.path(id).to_lowercase();
        self.path_terms.iter().all(|t| path.contains(t.as_str()))
    }

    /// `_buf`: one scratch string per thread for a whole lowercase name. The name filters compare the stored
    /// bytes in place and never need one.
    pub(crate) fn matches_with(&self, idx: &Index, id: EntryId, r: &Resolved, _buf: &mut String) -> bool {
        if id == ROOT || (id as usize) >= idx.len() || !idx.is_live(id) {
            return false;
        }
        match self.kind {
            Kind::Any => {}
            Kind::Files if idx.is_dir(id) => return false,
            Kind::Folders if !idx.is_dir(id) => return false,
            _ => {}
        }
        if self.min_size.is_some() || self.max_size.is_some() {
            let s = entry_size(idx, id);
            if self.min_size.is_some_and(|m| s < m) || self.max_size.is_some_and(|m| s > m) {
                return false;
            }
        }
        if self.after.is_some() || self.before.is_some() {
            let m = idx.mtime(id);
            if self.after.is_some_and(|a| m < a) || self.before.is_some_and(|b| m >= b) {
                return false;
            }
        }
        if !self.cats.is_empty() && !self.cats.contains(&idx.category(id)) {
            return false;
        }
        // The name filters read the name's stored bytes in place, ASCII capitals folded on the fly: the lowercase
        // name is never built.
        if !self.exts.is_empty() || !self.name_f.is_empty() || !self.excl_f.is_empty() || !self.globs.is_empty() {
            let (tail, len) = idx.lower_scan(id);
            let src = &tail[..len];
            if !self.exts.is_empty() {
                let e = if idx.is_dir(id) { &[][..] } else { ext_of_bytes(src) };
                if !self.exts.iter().any(|x| fold::eq_lowered(e, x.as_bytes())) {
                    return false;
                }
            }
            if !self.name_f.iter().all(|n| fold::contains(tail, len, n)) || self.excl_f.iter().any(|n| fold::contains(tail, len, n)) {
                return false;
            }
            if !self.globs.iter().all(|g| glob_match(g.as_bytes(), src)) {
                return false;
            }
        }
        for u in &r.under {
            let ok = match u {
                Under::Dir(None) => false,
                Under::Dir(Some(d)) => *d != id && idx.is_ancestor(*d, id),
                Under::Name(n) => {
                    let mut cur = idx.parent(id);
                    let mut found = false;
                    for _ in 0..4096 {
                        if idx.lower_eq(cur, n) {
                            found = true;
                            break;
                        }
                        if cur == ROOT {
                            break;
                        }
                        cur = idx.parent(cur);
                    }
                    found
                }
            };
            if !ok {
                return false;
            }
        }
        r.paths.iter().all(|t| path_term_matches(idx, id, t, &r.root_parts))
    }

    /// Match quality against the name of the first positive term, phrase or glob:
    /// 0 exact, 1 prefix, 2 contains (also 0 when there is nothing to rank by). Compares in place, like
    /// `lower_eq` and `lower_starts_with`, reading the name once (it runs for every hit).
    pub(crate) fn rank(&self, idx: &Index, id: EntryId) -> u8 {
        let Some(t) = self.terms.first().or_else(|| self.phrases.first()) else { return 0 };
        let (tail, len) = idx.lower_scan(id);
        let (low, t) = (&tail[..len], t.as_bytes());
        if fold::eq_lowered(low, t) {
            0
        } else if low.len() >= t.len() && fold::eq_lowered(&low[..t.len()], t) {
            1
        } else {
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{fake_index, fake_index_at};

    /// 2026-11-25T15:00:00-03:00
    pub(crate) fn clock() -> Clock {
        Clock { now: 1_795_629_600, utc_offset_secs: -10_800 }
    }

    fn p(s: &str) -> Query {
        parse(s, &clock())
    }

    /// The matcher over whole lowercase names (`name_lower`, as stored before 0.2): the oracle for the in-place one.
    fn oracle(q: &Query, idx: &Index, id: EntryId) -> bool {
        if id == ROOT || !idx.is_live(id) {
            return false;
        }
        match q.kind {
            Kind::Files if idx.is_dir(id) => return false,
            Kind::Folders if !idx.is_dir(id) => return false,
            _ => {}
        }
        let size = entry_size(idx, id);
        if q.min_size.is_some_and(|m| size < m) || q.max_size.is_some_and(|m| size > m) {
            return false;
        }
        let m = idx.mtime(id);
        if q.after.is_some_and(|a| m < a) || q.before.is_some_and(|b| m >= b) {
            return false;
        }
        if !q.cats.is_empty() && !q.cats.contains(&idx.category(id)) {
            return false;
        }
        let low = idx.name_lower(id).into_owned();
        if !q.exts.is_empty() {
            let e = if idx.is_dir(id) { "" } else { crate::index::ext_of(&low) };
            if !q.exts.iter().any(|x| x == e) {
                return false;
            }
        }
        if !q.terms.iter().chain(&q.phrases).all(|t| low.contains(t.as_str())) || q.excludes.iter().any(|t| low.contains(t.as_str())) {
            return false;
        }
        if !q.globs.iter().all(|g| glob_match(g.as_bytes(), low.as_bytes())) {
            return false;
        }
        for u in q.under.iter() {
            let ok = if u.contains(':') || u.starts_with('\\') {
                idx.find_path(u).is_some_and(|d| d != id && idx.is_ancestor(d, id))
            } else {
                let mut cur = idx.parent(id);
                loop {
                    if idx.name_lower(cur) == u.as_str() {
                        break true;
                    }
                    if cur == ROOT {
                        break false;
                    }
                    cur = idx.parent(cur);
                }
            };
            if !ok {
                return false;
            }
        }
        q.path_terms_by_full_path(idx, id)
    }

    fn oracle_rank(q: &Query, idx: &Index, id: EntryId) -> u8 {
        let low = idx.name_lower(id);
        match q.terms.first().or_else(|| q.phrases.first()) {
            None => 0,
            Some(t) if low == t.as_str() => 0,
            Some(t) if low.starts_with(t.as_str()) => 1,
            Some(_) => 2,
        }
    }

    #[test]
    fn matcher_matches_the_lowercase_oracle() {
        let big = crate::testutil::realistic_index(30_000);
        let long = format!("C:\\s\\Un Nombre Bastante Largo, De Más De Sesenta Y Cuatro Bytes: {} README.TXT", "x".repeat(40));
        let small = fake_index(&[
            ("C:\\s\\readme.txt", 1, 0),
            ("C:\\s\\README.TXT", 1, 0),
            ("C:\\s\\Año.txt", 1, 0),
            ("C:\\s\\ÑANDÚ.txt", 1, 0),
            ("C:\\s\\ÁRBOL.txt", 1, 0),
            ("C:\\s\\İstanbul.txt", 1, 0),
            ("C:\\s\\ẞ.txt", 1, 0),
            ("C:\\s\\Un Nombre De Treinta Y Tres Bytes.TXT", 1, 0),
            (long.as_str(), 1, 0),
            ("C:\\Program Files\\Reporte AÑO\\Datos.JSON", 1, 0),
        ]);
        let mut queries: Vec<&str> = crate::testutil::SYNTH_QUERIES.to_vec();
        let required = queries.len() + 3;
        queries.extend(["ÑANDÚ", "año", "md"]);
        queries.extend([
            "-microsoft e", "\"reporte año\"", "*.JPG", "img_*", "ext:JPG;png", "e en:program8", "datos -JSON", "readme",
            "i̇stanbul", "ẞ", "txt", "ext:TXT", "-readme txt", "*año*", "bytes", "readme.txt", "en:\"c:\\program files\" json",
            "carpeta: reporte", "archivo: e",
        ]);
        let mut found = vec![0usize; queries.len()];
        for idx in [&big, &small] {
            for (k, query) in queries.iter().enumerate() {
                let q = p(query);
                let under = q.resolve(idx);
                let mut buf = String::new();
                for id in 0..idx.len() as EntryId {
                    let want = oracle(&q, idx, id);
                    assert_eq!(q.matches_with(idx, id, &under, &mut buf), want, "{query:?} on {:?}", idx.name(id));
                    if want {
                        found[k] += 1;
                        assert_eq!(q.rank(idx, id), oracle_rank(&q, idx, id), "rank of {:?} for {query:?}", idx.name(id));
                    }
                }
            }
        }
        for (query, n) in queries.iter().zip(&found).take(required) {
            assert!(*n > 0, "{query:?} found nothing: the comparison would be empty");
        }
        assert!(found.iter().filter(|&&n| n > 0).count() >= queries.len() - 2, "{found:?}");
    }

    /// Every live entry but the root (which never matches) agrees with the full-path oracle on a query of path
    /// terms only. Returns how many entries matched.
    fn agrees_with_full_paths(idx: &Index, query: &str) -> usize {
        let q = p(query);
        assert!(!q.path_terms.is_empty() && q.terms.is_empty() && q.globs.is_empty(), "{query:?} must be path terms only");
        let r = q.resolve(idx);
        let mut buf = String::new();
        assert!(!q.matches_with(idx, ROOT, &r, &mut buf), "{query:?} matched the root");
        let mut n = 0;
        for id in (1..idx.len() as EntryId).filter(|&id| idx.is_live(id)) {
            let want = q.path_terms_by_full_path(idx, id);
            assert_eq!(q.matches_with(idx, id, &r, &mut buf), want, "{query:?} on {:?} (root {:?})", idx.path(id), idx.root_name());
            n += want as usize;
        }
        n
    }

    #[test]
    fn path_terms_match_like_full_paths() {
        let rels = [
            "Users\\usuario\\Desktop\\proyecto\\Docs\\informe.txt",
            "Users\\usuario\\Desktop\\Proy\\mis docs\\b",
            "Users\\usuario\\Desktop\\docs.bak",
            "Users\\usuario\\Documents\\Docs\\a\\b\\ab",
            "Ñandú\\ÁRBOL\\a",
            "İstanbul\\a\\b",
            "İstanbul\\ab",
            "ΟΔΟΣ\\a",
            "a\\ab\\b",
            "b\\a\\b\\ab",
            "Docs\\proyecto",
            "mis docs\\Desktop\\Proy\\a",
        ];
        // The first part of each path is the root (`fake_index_at` skips it).
        let files: Vec<String> = rels.iter().map(|r| format!("C:\\{r}")).collect();
        let files: Vec<(&str, u64, i64)> = files.iter().map(|f| (f.as_str(), 1, 0)).collect();
        // A volume, and a root with several parts, as a test walk has.
        let trees = [fake_index(&files), fake_index_at("C:\\Users\\usuario\\AppData\\Local\\Temp\\abc", &files)];
        let terms = [
            "docs\\", "\\docs", "\\docs\\", "desktop\\proy", "s\\p", "a\\\\b", "\\", "\\\\", "c:\\users", "c:\\",
            "temp\\abc\\docs", "abc\\", "ñandú\\árbol", "i\u{307}stanbul\\a", "\\a\\b\\", "users\\usuario\\desktop",
            // Lowercased by `parse` as a whole: the final sigma before '\' is 'ς', as in the name alone.
            "ΟΔΟΣ\\a", "οδοσ\\a",
            // Two path terms at once.
            "desktop\\proy docs\\",
        ];
        let mut found = 0;
        for term in terms {
            let n: usize = trees.iter().map(|idx| agrees_with_full_paths(idx, term)).sum();
            found += (n > 0) as usize;
        }
        assert!(found >= 8, "only {found} terms found something: the comparison would be empty");
    }

    #[test]
    fn path_terms_random_trees_match_the_oracle() {
        const NAMES: [&str; 7] = ["a", "b", "ab", "ba", "Ab", "á", "Á"];
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut rng = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut pick = |n: usize| (rng() % n as u64) as usize;
        let roots = ["C:", "C:\\ba\\Ab"];
        let mut trees = Vec::new();
        for root in roots {
            let mut idx = Index::new(root);
            let mut dirs = vec![ROOT];
            for _ in 0..2_000 {
                let parent = dirs[pick(dirs.len())];
                let dir = pick(5) < 2;
                let id = idx.add(crate::index::NewEntry { parent, name: NAMES[pick(NAMES.len())], size: 1, alloc: 1, mtime: 0, flags: crate::index::Flags(if dir { crate::index::Flags::DIR } else { 0 }) });
                if dir {
                    dirs.push(id);
                }
            }
            idx.finalize();
            trees.push(idx);
        }
        let live: usize = trees.iter().map(|idx| (1..idx.len() as EntryId).filter(|&id| idx.is_live(id)).count()).sum();
        let (mut hits, mut finding) = (0usize, 0usize);
        for _ in 0..300 {
            let segs: Vec<&str> = (0..2 + pick(3)).map(|_| if pick(4) == 0 { "" } else { NAMES[pick(NAMES.len())] }).collect();
            let term = segs.join("\\");
            let n: usize = trees.iter().map(|idx| agrees_with_full_paths(idx, &term)).sum();
            hits += n;
            finding += (n > 0) as usize;
        }
        // Neither side of the comparison is trivial: many terms find something, and most entries are left out.
        assert!(finding >= 100, "{finding} of 300 terms found something");
        assert!(hits > 300 * live / 50 && hits < 300 * live / 2, "{hits} matches of {}", 300 * live);
    }

    #[test]
    fn clock_constants_are_right() {
        // 2026-11-25T18:00:00Z and local midnight 2026-11-25T03:00:00Z.
        assert_eq!(days_from_civil(2026, 11, 25) * DAY + 18 * 3600, 1_795_629_600);
        assert_eq!(local_midnight(&clock()), 1_795_575_600);
    }

    #[test]
    fn parse_terms_and_filters() {
        let q = p("foto ext:jpg;png >1gb en:Desktop -tmp");
        assert_eq!(q.terms, ["foto"]);
        assert_eq!(q.exts, ["jpg", "png"]);
        assert_eq!(q.min_size, Some(1 << 30));
        assert_eq!(q.under, ["desktop"]);
        assert_eq!(q.excludes, ["tmp"]);
    }

    #[test]
    fn parse_sizes() {
        assert_eq!(p("<10mb").max_size, Some(10 << 20));
        for s in ["tamaño:1gb..5gb", "tamano:1gb..5gb"] {
            let q = p(s);
            assert_eq!((q.min_size, q.max_size), (Some(1 << 30), Some(5 << 30)));
        }
        assert_eq!(p(">1.5GB").min_size, Some(3 << 29));
        assert_eq!(p(">1,5gb").min_size, Some(3 << 29));
        assert_eq!(p("tamaño:>2kb").min_size, Some(2048));
        // Not a size: a plain term.
        let q = p(">abc");
        assert_eq!((q.min_size, q.terms.clone()), (None, vec![">abc".to_string()]));
    }

    #[test]
    fn parse_dates() {
        let c = clock();
        assert_eq!(parse("fecha:hoy", &c).after, Some(1_795_575_600));
        // 2026-01-01T00:00-03:00
        assert_eq!(parse(">2026-01-01", &c).after, Some(1_767_236_400));
        assert_eq!(parse("<2026-01-01", &c).before, Some(1_767_236_400));
        assert_eq!(parse("fecha:semana", &c).after, Some(c.now - 7 * DAY));
        assert_eq!(parse("fecha:mes", &c).after, Some(c.now - 30 * DAY));
        assert_eq!(parse("fecha:ano", &c).after, Some(c.now - 365 * DAY));
        assert_eq!(parse("fecha:año", &c).after, Some(c.now - 365 * DAY));
        assert_eq!(parse("fecha:nunca", &c).terms, ["fecha:nunca"]);
    }

    #[test]
    fn parse_quotes_glob_kind() {
        let q = p("\"mi archivo\" *.gguf carpeta:");
        assert_eq!(q.phrases, ["mi archivo"]);
        assert_eq!(q.globs, ["*.gguf"]);
        assert_eq!(q.kind, Kind::Folders);
        assert!(q.terms.is_empty());
        let q = p("en:\"C:\\Program Files\" x");
        assert_eq!(q.under, ["c:\\program files"]);
        assert_eq!(q.terms, ["x"]);
        assert_eq!(p("a\\b").path_terms, ["a\\b"]);
    }

    #[test]
    fn parse_tipo() {
        assert_eq!(p("tipo:video").cats, [Category::Video]);
        assert_eq!(p("tipo:imágenes").cats, [Category::Images]);
        assert_eq!(p("tipo:imagenes").cats, [Category::Images]);
        let q = p("tipo:xyz");
        assert!(q.cats.is_empty());
        assert_eq!(q.terms, ["tipo:xyz"]);
    }

    #[test]
    fn empty_queries() {
        assert!(p("").is_empty());
        assert!(p("   ").is_empty());
        assert!(p("-tmp").is_empty());
        assert!(!p("a").is_empty());
        assert!(!p("carpeta:").is_empty());
    }

    #[test]
    fn match_unicode_case_insensitive() {
        let idx = fake_index(&[("C:\\x\\año-ñandú.txt", 1, 0), ("C:\\x\\otro.txt", 1, 0)]);
        let q = p("AÑO");
        let hit = idx.find_path("C:\\x\\año-ñandú.txt").unwrap();
        let miss = idx.find_path("C:\\x\\otro.txt").unwrap();
        assert!(q.matches(&idx, hit));
        assert!(!q.matches(&idx, miss));
        assert!(p("ÑANDÚ").matches(&idx, hit));
    }

    #[test]
    fn glob_semantics() {
        assert!(glob_match(b"*.gguf", b"model.gguf"));
        assert!(!glob_match(b"*.gguf", b"model.gguf.bak"));
        assert!(glob_match(b"a?c", b"abc"));
        assert!(glob_match("a?c".as_bytes(), "añc".as_bytes()));
        assert!(glob_match(b"f*o*.jpg", b"foto-1.jpg"));
        assert!(!glob_match(b"a?", b"a"));
        assert!(glob_match(b"*", b""));
    }
}
