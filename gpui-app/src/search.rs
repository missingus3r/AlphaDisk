//! Buscar's state and its refresh rules, without GPUI (src/tabs/SearchTab.tsx). The window turns each `Action` into
//! engine calls on a background thread and feeds the replies back with `on_result`, `on_top` and `on_page`.
use alphadisk_lib::model::{EntryRow, SearchPage, SortKey};
use std::collections::{BTreeMap, HashSet};

/// Rows per page of a search (the engine's `page`).
pub const PAGE: usize = 200;
/// Index changes refresh the results at most this often (plus the engine's 500 ms: under 2 s).
pub const REFRESH_MS: u64 = 1500;
/// With the box empty the list shows this many of the largest files of every local disk.
pub const TOP: usize = 100;

/// What the window has to do next. `seq` tags the request: a reply whose `seq` is no longer the latest is dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// `Engine::search(q, sort)`, then `on_result(seq, …)`.
    Search { seq: u64, q: String, sort: SortKey },
    /// `views::top_rows` of every indexed local disk, merged, then `on_top(seq, …)`.
    Top { seq: u64 },
    /// Call `on_changed(at_ms)` again at that time.
    Later { at_ms: u64 },
}

pub struct SearchState {
    pub query: String,
    pub sort: SortKey,
    /// The latest request; replies of older ones are dropped.
    seq: u64,
    /// The engine's generation of the search on screen (0: the top is on screen).
    gen: u64,
    pub total: u64,
    /// Pages of the search on screen, by page number.
    pages: BTreeMap<usize, Vec<EntryRow>>,
    loading: HashSet<usize>,
    /// Pages kept from before a refresh: they stay on screen (no blank rows) until they reload under the new search.
    stale: HashSet<usize>,
    /// The largest files, shown while the box is empty.
    top: Vec<EntryRow>,
    pub selected: usize,
    /// A refresh is on its way (its `seq`).
    in_flight: Option<u64>,
    /// The index changed while a refresh was on its way or too soon after the last one.
    dirty: bool,
    last_run_ms: Option<u64>,
    /// The next reply is a refresh of the same query: it keeps the selection.
    keep: bool,
}

impl Default for SearchState {
    fn default() -> Self {
        SearchState {
            query: String::new(),
            sort: SortKey::Match,
            seq: 0,
            gen: 0,
            total: 0,
            pages: BTreeMap::new(),
            loading: HashSet::new(),
            stale: HashSet::new(),
            top: Vec::new(),
            selected: 0,
            in_flight: None,
            dirty: false,
            last_run_ms: None,
            keep: false,
        }
    }
}

impl SearchState {
    /// New text in the box: search now, or the top when it is empty. Starts from the first row.
    pub fn on_query(&mut self, q: String) -> Action {
        self.query = q;
        self.keep = false;
        self.request()
    }

    /// A request for the current text; it is the one in flight until its reply (or a newer request) arrives.
    fn request(&mut self) -> Action {
        self.seq += 1;
        self.in_flight = Some(self.seq);
        if self.showing_top() {
            Action::Top { seq: self.seq }
        } else {
            Action::Search { seq: self.seq, q: self.query.clone(), sort: self.sort }
        }
    }

    /// After a reply: a refresh that had to wait runs now (or is scheduled).
    fn follow_up(&mut self, seq: u64, now_ms: u64) -> Action {
        if self.in_flight == Some(seq) {
            self.in_flight = None;
        }
        if self.dirty && self.in_flight.is_none() {
            self.on_changed(now_ms)
        } else {
            Action::None
        }
    }

    /// Another order: the same text from the first row.
    pub fn on_sort(&mut self, sort: SortKey) -> Action {
        self.sort = sort;
        let q = std::mem::take(&mut self.query);
        self.on_query(q)
    }

    /// The index changed: the same query again, at most every `REFRESH_MS` and one at a time.
    pub fn on_changed(&mut self, now_ms: u64) -> Action {
        if self.in_flight.is_some() {
            self.dirty = true;
            return Action::None;
        }
        if let Some(last) = self.last_run_ms.filter(|&l| now_ms < l + REFRESH_MS) {
            self.dirty = true;
            return Action::Later { at_ms: last + REFRESH_MS };
        }
        self.dirty = false;
        self.last_run_ms = Some(now_ms);
        self.keep = true;
        self.request()
    }

    /// A volume's whole index was replaced: its rows are gone, so the same query runs again (same rules).
    pub fn on_reset(&mut self, now_ms: u64) -> Action {
        self.on_changed(now_ms)
    }

    /// The reply of `Search { seq }`. Returns what to do next (a refresh that waited for this one).
    pub fn on_result(&mut self, seq: u64, page: SearchPage, now_ms: u64) -> Action {
        if seq == self.seq && !self.showing_top() {
            self.gen = page.gen;
            self.total = page.total;
            // A refresh of the same query keeps the other pages on screen and reloads them; anything else starts over.
            let total = page.total as usize;
            if self.keep {
                self.pages.retain(|&p, _| p != 0 && p * PAGE < total);
            } else {
                self.pages.clear();
            }
            self.stale = self.pages.keys().copied().collect();
            self.loading.clear();
            if !page.rows.is_empty() {
                self.pages.insert(0, page.rows);
            }
            self.place_selection();
        }
        self.follow_up(seq, now_ms)
    }

    /// A refresh keeps the selected row inside the new list; anything else starts from the first row.
    fn place_selection(&mut self) {
        self.selected = if self.keep { self.selected.min(self.count().saturating_sub(1)) } else { 0 };
        self.keep = false;
    }

    /// The reply of `Top { seq }`.
    pub fn on_top(&mut self, seq: u64, rows: Vec<EntryRow>, now_ms: u64) -> Action {
        if seq == self.seq && self.showing_top() {
            self.gen = 0;
            self.total = 0;
            self.pages.clear();
            self.stale.clear();
            self.loading.clear();
            self.top = rows;
            self.place_selection();
        }
        self.follow_up(seq, now_ms)
    }

    /// Page `p` of the engine search `gen` (only kept if that search is still on screen).
    pub fn on_page(&mut self, gen: u64, p: usize, rows: Vec<EntryRow>) -> bool {
        // Empty: a newer search took over in the engine. The page stays on its way (not asked again in a loop);
        // that search's reply clears it.
        if gen != self.gen || rows.is_empty() {
            return false;
        }
        self.loading.remove(&p);
        self.stale.remove(&p);
        self.pages.insert(p, rows);
        true
    }

    /// Pages the list needs for rows `from..to` that are neither here nor on their way, marked as on their way.
    /// Returns `(gen, page)` pairs for `Engine::page(gen, page * PAGE, PAGE)`.
    pub fn missing_pages(&mut self, from: usize, to: usize) -> Vec<(u64, usize)> {
        if self.gen == 0 {
            return Vec::new();
        }
        let end = to.min(self.total as usize);
        let mut out = Vec::new();
        let mut p = from / PAGE;
        while p * PAGE < end {
            if (!self.pages.contains_key(&p) || self.stale.contains(&p)) && self.loading.insert(p) {
                out.push((self.gen, p));
            }
            p += 1;
        }
        out
    }

    /// Rows in the list: the search's total, or the top's length with the box empty.
    pub fn count(&self) -> usize {
        if self.showing_top() {
            self.top.len()
        } else {
            self.total as usize
        }
    }

    /// Row `i`, if its page is here.
    pub fn row(&self, i: usize) -> Option<&EntryRow> {
        if self.showing_top() {
            self.top.get(i)
        } else {
            self.pages.get(&(i / PAGE))?.get(i % PAGE)
        }
    }

    /// Whether the list shows the top (the box is empty).
    pub fn showing_top(&self) -> bool {
        self.query.trim().is_empty()
    }

    /// The largest row loaded: the bars of the rows are proportional to it.
    pub fn max_alloc(&self) -> u64 {
        if self.showing_top() {
            self.top.iter().map(|r| r.alloc).max().unwrap_or(0)
        } else {
            self.pages.values().flatten().map(|r| r.alloc).max().unwrap_or(0)
        }
    }

    /// False while a new query (not a refresh) is on its way: «Nada coincide» waits for its reply.
    pub fn settled(&self) -> bool {
        self.in_flight.is_none() || self.keep
    }

    /// Moves the selection by `delta` rows, inside the list.
    pub fn move_selection(&mut self, delta: isize) {
        let last = self.count().saturating_sub(1) as isize;
        self.selected = (self.selected as isize + delta).clamp(0, last) as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, alloc: u64) -> EntryRow {
        EntryRow { key: alloc, id: alloc as u32, name: name.into(), dir: "/".into(), is_dir: false, size: alloc, alloc, mtime: 0, cat: 9, volume: "/".into(), cloud: false, deleted: false }
    }
    fn page(gen: u64, total: u64, n: usize) -> SearchPage {
        SearchPage { gen, total, rows: (0..n).map(|i| row(&format!("r{i}"), i as u64)).collect() }
    }
    fn seq_of(a: &Action) -> u64 {
        match a {
            Action::Search { seq, .. } | Action::Top { seq } => *seq,
            other => panic!("not a request: {other:?}"),
        }
    }

    #[test]
    fn changed_within_1500ms_waits() {
        let mut s = SearchState::default();
        let first = s.on_query("x".into());
        s.on_result(seq_of(&first), page(1, 1, 1), 0);
        let a = s.on_changed(0);
        assert!(matches!(a, Action::Search { .. }), "the first change refreshes now: {a:?}");
        s.on_result(seq_of(&a), page(2, 1, 1), 100);
        assert_eq!(s.on_changed(400), Action::Later { at_ms: 1500 });
        assert!(matches!(s.on_changed(1500), Action::Search { .. }), "at 1500 ms it runs");
    }

    #[test]
    fn one_search_in_flight() {
        let mut s = SearchState::default();
        let first = s.on_query("x".into());
        s.on_result(seq_of(&first), page(1, 1, 1), 0);
        let a = s.on_changed(0);
        assert_eq!(s.on_changed(2000), Action::None, "a refresh is on its way: wait for it");
        let next = s.on_result(seq_of(&a), page(2, 1, 1), 2100);
        assert!(matches!(next, Action::Search { .. }), "the change that waited runs after the reply: {next:?}");
    }

    #[test]
    fn late_result_of_old_query_is_dropped() {
        let mut s = SearchState::default();
        let a = s.on_query("a".into());
        let top = s.on_query(String::new());
        assert!(matches!(top, Action::Top { .. }));
        s.on_top(seq_of(&top), vec![row("big", 9), row("small", 1)], 0);
        s.on_result(seq_of(&a), page(1, 500, 200), 10);
        assert!(s.showing_top());
        assert_eq!(s.count(), 2);
        assert_eq!(s.row(0).map(|r| r.name.as_str()), Some("big"));
    }

    #[test]
    fn reset_clamps_selection() {
        let mut s = SearchState::default();
        let a = s.on_query("x".into());
        s.on_result(seq_of(&a), page(1, 100, 100), 0);
        s.selected = 50;
        let r = s.on_reset(5000);
        s.on_result(seq_of(&r), page(2, 10, 10), 5100);
        assert_eq!(s.selected, 9);
        assert_eq!(s.count(), 10);
    }

    #[test]
    fn a_new_query_starts_from_the_first_row() {
        let mut s = SearchState::default();
        let a = s.on_query("x".into());
        s.on_result(seq_of(&a), page(1, 100, 100), 0);
        s.selected = 50;
        let b = s.on_query("xy".into());
        s.on_result(seq_of(&b), page(2, 80, 80), 10);
        assert_eq!(s.selected, 0);
    }

    #[test]
    fn pages_beyond_the_first_are_asked_once() {
        let mut s = SearchState::default();
        let a = s.on_query("x".into());
        s.on_result(seq_of(&a), page(7, 450, 200), 0);
        assert_eq!(s.missing_pages(150, 260), [(7, 1)]);
        assert!(s.missing_pages(150, 260).is_empty(), "already on its way");
        assert!(s.on_page(7, 1, (0..200).map(|i| row("p1", i)).collect()));
        assert_eq!(s.row(250).map(|r| r.name.as_str()), Some("p1"));
        assert_eq!(s.missing_pages(390, 500), [(7, 2)], "only up to the total");
        assert!(!s.on_page(6, 2, vec![row("old", 1)]));
        assert!(s.row(400).is_none(), "a page of another search is dropped");
    }

    #[test]
    fn max_alloc_is_the_largest_loaded_row() {
        let mut s = SearchState::default();
        let t = s.on_query(String::new());
        s.on_top(seq_of(&t), vec![row("a", 9), row("b", 1)], 0);
        assert_eq!(s.max_alloc(), 9);
        let a = s.on_query("x".into());
        s.on_result(seq_of(&a), page(1, 300, 200), 10);
        assert_eq!(s.max_alloc(), 199);
    }

    #[test]
    fn settled_only_after_a_new_query_replies() {
        let mut s = SearchState::default();
        let a = s.on_query("x".into());
        assert!(!s.settled(), "a new query is on its way");
        s.on_result(seq_of(&a), page(1, 0, 0), 10);
        assert!(s.settled());
        let r = s.on_changed(5000);
        assert!(matches!(r, Action::Search { .. }));
        assert!(s.settled(), "a refresh leaves what is on screen");
    }

    #[test]
    fn a_refresh_keeps_the_scrolled_pages_until_they_reload() {
        let mut s = SearchState::default();
        let a = s.on_query("x".into());
        s.on_result(seq_of(&a), page(7, 450, 200), 0);
        assert_eq!(s.missing_pages(150, 260), [(7, 1)]);
        assert!(s.on_page(7, 1, (0..200).map(|i| row("old", i)).collect()));
        let r = s.on_changed(5000);
        s.on_result(seq_of(&r), page(8, 450, 200), 5100);
        assert_eq!(s.row(250).map(|r| r.name.as_str()), Some("old"), "no blank rows while the page reloads");
        assert_eq!(s.missing_pages(150, 260), [(8, 1)], "asked again under the new search");
        assert!(s.on_page(8, 1, (0..200).map(|i| row("new", i)).collect()));
        assert_eq!(s.row(250).map(|r| r.name.as_str()), Some("new"));
    }

    #[test]
    fn a_new_query_drops_the_old_pages() {
        let mut s = SearchState::default();
        let a = s.on_query("x".into());
        s.on_result(seq_of(&a), page(7, 450, 200), 0);
        s.missing_pages(150, 260);
        s.on_page(7, 1, (0..200).map(|i| row("old", i)).collect());
        let b = s.on_query("xy".into());
        s.on_result(seq_of(&b), page(8, 450, 200), 10);
        assert!(s.row(250).is_none(), "another query: the old rows mean nothing");
    }

    #[test]
    fn an_empty_page_reply_is_not_asked_again() {
        let mut s = SearchState::default();
        let a = s.on_query("x".into());
        s.on_result(seq_of(&a), page(7, 450, 200), 0);
        assert_eq!(s.missing_pages(150, 260), [(7, 1)]);
        assert!(!s.on_page(7, 1, vec![]), "nothing to show: no repaint");
        assert!(s.missing_pages(150, 260).is_empty(), "a newer search is on its way: its reply asks again");
    }

    #[test]
    fn selection_stays_inside_the_list() {
        let mut s = SearchState::default();
        let t = s.on_query(String::new());
        s.on_top(seq_of(&t), vec![row("a", 3), row("b", 2), row("c", 1)], 0);
        s.move_selection(-1);
        assert_eq!(s.selected, 0);
        s.move_selection(5);
        assert_eq!(s.selected, 2);
    }
}
