//! The launcher's list: the sections its providers answer the query with,
//! with one of their entries selected.

use gpui_kit::SharedString;

use crate::results::{ResultEntry, ResultId, ResultSection};

/// One line of the list.
pub enum Row {
    /// Titles the entries below it.
    Header(SharedString),
    Entry(ResultEntry),
}

/// What happens to the selection when the rows are rebuilt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    /// Select the first entry, the best match: the query changed.
    First,
    /// Keep the entry the user selected if it is still listed: a provider's
    /// results changed. Until the user moves the selection, it stays on the
    /// first entry.
    Keep,
}

#[derive(Default)]
pub struct ResultList {
    rows: Vec<Row>,
    /// The indices of the entries in `rows`, in order.
    entry_rows: Vec<usize>,
    /// The index in `entry_rows` of the selected entry.
    selected: Option<usize>,
    /// Whether the user picked the selected entry, rather than it being the
    /// first by default.
    is_user_selection: bool,
}

impl ResultList {
    /// Rebuilds the rows from `sections`, in order: each one's title, then
    /// its entries. Sections without entries are left out.
    pub fn update(&mut self, sections: Vec<ResultSection>, selection: Selection) {
        let kept = match selection {
            Selection::Keep if self.is_user_selection => {
                self.selected_entry().map(|entry| entry.id().clone())
            }
            Selection::Keep | Selection::First => None,
        };

        self.rows.clear();
        self.entry_rows.clear();
        for section in sections {
            if section.is_empty() {
                continue;
            }
            let (title, entries) = section.into_parts();
            self.rows.push(Row::Header(title));
            for entry in entries {
                self.entry_rows.push(self.rows.len());
                self.rows.push(Row::Entry(entry));
            }
        }

        self.selected = kept.and_then(|id| self.position_of(&id));
        self.is_user_selection = self.selected.is_some();
        if self.selected.is_none() && !self.entry_rows.is_empty() {
            self.selected = Some(0);
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Whether there is nothing to select.
    pub fn is_empty(&self) -> bool {
        self.entry_rows.is_empty()
    }

    pub fn selected_entry(&self) -> Option<&ResultEntry> {
        match &self.rows[self.selected_row_ix()?] {
            Row::Entry(entry) => Some(entry),
            Row::Header(_) => None,
        }
    }

    /// The selected entry's index in [`rows`](Self::rows).
    pub fn selected_row_ix(&self) -> Option<usize> {
        self.selected.map(|ix| self.entry_rows[ix])
    }

    /// Moves the selection by `delta` entries, stopping at either end.
    /// Returns whether it moved.
    pub fn select_by(&mut self, delta: isize) -> bool {
        let Some(last) = self.entry_rows.len().checked_sub(1) else {
            return false;
        };
        let current = self.selected.unwrap_or(0);
        let next = current.saturating_add_signed(delta).min(last);
        let moved = self.selected != Some(next);
        self.selected = Some(next);
        self.is_user_selection |= moved;
        moved
    }

    /// Selects the entry with `id`. Returns whether it is listed.
    pub fn select(&mut self, id: &ResultId) -> bool {
        let position = self.position_of(id);
        if position.is_some() {
            self.selected = position;
            self.is_user_selection = true;
        }
        position.is_some()
    }

    fn position_of(&self, id: &ResultId) -> Option<usize> {
        self.entry_rows
            .iter()
            .position(|&row_ix| match &self.rows[row_ix] {
                Row::Entry(entry) => entry.id() == id,
                Row::Header(_) => false,
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Empty, IntoElement as _};

    use super::*;

    fn section(title: &str, labels: &[&str]) -> ResultSection {
        ResultSection::new(title.to_owned()).entries(labels.iter().map(|label| {
            ResultEntry::new(id(label), label.to_string(), |_, _| {
                Empty.into_any_element()
            })
        }))
    }

    fn id(label: &str) -> ResultId {
        ResultId::new(format!("test:{label}"))
    }

    fn list(sections: Vec<ResultSection>) -> ResultList {
        let mut list = ResultList::default();
        list.update(sections, Selection::First);
        list
    }

    fn lines(list: &ResultList) -> Vec<String> {
        list.rows()
            .iter()
            .map(|row| match row {
                Row::Header(title) => format!("# {title}"),
                Row::Entry(entry) => entry.label().to_string(),
            })
            .collect()
    }

    fn selected(list: &ResultList) -> Option<String> {
        list.selected_entry().map(|entry| entry.label().to_string())
    }

    #[test]
    fn sections_are_listed_in_order_and_the_first_entry_is_selected() {
        let list = list(vec![
            section("Calculator", &["4"]),
            section("Results", &["Files", "Firefox"]),
        ]);
        assert_eq!(
            lines(&list),
            ["# Calculator", "4", "# Results", "Files", "Firefox"]
        );
        assert!(!list.is_empty());
        assert_eq!(selected(&list).as_deref(), Some("4"));
        assert_eq!(list.selected_row_ix(), Some(1));
    }

    #[test]
    fn a_section_without_entries_is_left_out() {
        let list = list(vec![section("Calculator", &[]), section("Results", &["A"])]);
        assert_eq!(lines(&list), ["# Results", "A"]);
    }

    #[test]
    fn no_sections_leave_no_rows_and_no_selection() {
        let list = list(Vec::new());
        assert!(list.rows().is_empty());
        assert!(list.is_empty());
        assert_eq!(selected(&list), None);
        assert_eq!(list.selected_row_ix(), None);
    }

    #[test]
    fn moving_the_selection_skips_headers_and_stops_at_the_ends() {
        let mut list = list(vec![section("One", &["A", "B"]), section("Two", &["C"])]);
        assert!(!list.select_by(-1));
        assert_eq!(selected(&list).as_deref(), Some("A"));
        assert!(list.select_by(1));
        assert_eq!(selected(&list).as_deref(), Some("B"));
        // Over the second section's header.
        assert!(list.select_by(1));
        assert_eq!(selected(&list).as_deref(), Some("C"));
        assert_eq!(list.selected_row_ix(), Some(4));
        assert!(!list.select_by(1));
        assert!(list.select_by(-10));
        assert_eq!(selected(&list).as_deref(), Some("A"));
    }

    #[test]
    fn a_change_keeps_the_selected_entry() {
        let mut list = list(vec![section("Apps", &["A", "B", "C"])]);
        list.select_by(2);
        // "C" moves up when "A" goes.
        list.update(vec![section("Apps", &["B", "C"])], Selection::Keep);
        assert_eq!(selected(&list).as_deref(), Some("C"));

        // Once it is gone too, the first entry is selected.
        list.update(vec![section("Apps", &["B"])], Selection::Keep);
        assert_eq!(selected(&list).as_deref(), Some("B"));
    }

    #[test]
    fn a_change_keeps_a_selected_entry_that_another_section_pushes_down() {
        let mut list = list(vec![section("Results", &["A", "B"])]);
        list.select_by(1);
        list.update(
            vec![
                section("Calculator", &["4"]),
                section("Results", &["A", "B"]),
            ],
            Selection::Keep,
        );
        assert_eq!(selected(&list).as_deref(), Some("B"));
        assert_eq!(list.selected_row_ix(), Some(4));
    }

    #[test]
    fn a_change_moves_a_default_selection_to_the_new_first_entry() {
        // Opened before the apps were scanned: only commands were listed.
        let mut list = list(vec![section("Commands", &["Hermit Settings"])]);
        list.update(
            vec![
                section("Applications", &["Files"]),
                section("Commands", &["Hermit Settings"]),
            ],
            Selection::Keep,
        );
        assert_eq!(selected(&list).as_deref(), Some("Files"));
    }

    #[test]
    fn a_new_query_selects_the_first_entry() {
        let mut list = list(vec![section("Apps", &["Alpha", "Beta", "Alphabet"])]);
        list.select_by(2);
        list.update(
            vec![section("Results", &["Alpha", "Alphabet"])],
            Selection::First,
        );
        assert_eq!(selected(&list).as_deref(), Some("Alpha"));
    }

    #[test]
    fn selects_an_entry_by_id() {
        let mut list = list(vec![section("Apps", &["A", "B"])]);
        assert!(list.select(&id("B")));
        assert_eq!(selected(&list).as_deref(), Some("B"));
        assert!(!list.select(&id("Z")));
        assert_eq!(selected(&list).as_deref(), Some("B"));
    }
}
