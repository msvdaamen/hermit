//! The launcher's list: the calculator's answer and the items that match the
//! query, in sections, with one of them selected.

use std::sync::Arc;

use hermit_calculator::Answer;
use hermit_search::{ItemId, MatchText, Ranker, SearchItem};

/// The header over ranked results, which mix every kind of item.
const RESULTS_TITLE: &str = "Results";

/// The header over the calculator's answer.
const CALCULATOR_TITLE: &str = "Calculator";

/// One line of the list.
pub enum Row {
    /// Titles the rows below it.
    Header(&'static str),
    /// The calculator's answer to the query, above the items.
    Answer(Arc<Answer>),
    Item(Arc<SearchItem>),
}

/// What happens to the selection when the rows are rebuilt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    /// Select the best match: the query changed.
    First,
    /// Keep the item the user selected if it is still listed: the items were
    /// rescanned. Until the user moves the selection, it stays on the first item.
    Keep,
}

#[derive(Default)]
pub struct Results {
    rows: Vec<Row>,
    /// The indices of the rows that can be selected, the answer and the
    /// items, in order.
    item_rows: Vec<usize>,
    /// The index in `item_rows` of the selected row.
    selected: Option<usize>,
    /// Whether the user picked the selected row, rather than it being the
    /// first by default.
    is_user_selection: bool,
    /// Whether ranked results mix kinds under one header, so each row names
    /// its kind.
    is_mixed: bool,
}

impl Results {
    /// Rebuilds the rows for `query`. A blank query lists every item in a
    /// section per kind; otherwise the matches are listed best first, helped
    /// by each item's `usage`: see [`Usage::score`](hermit_search::usage::Usage::score).
    /// The calculator's `answer` to the query, if any, comes first.
    pub fn update(
        &mut self,
        query: &str,
        answer: Option<Answer>,
        items: &[Arc<SearchItem>],
        usage: impl Fn(&ItemId) -> f64,
        ranker: &mut Ranker,
        selection: Selection,
    ) {
        let kept = match selection {
            Selection::Keep if self.is_user_selection => {
                self.selected_item().map(|item| item.id().clone())
            }
            Selection::Keep | Selection::First => None,
        };

        let ranked = ranker.rank(query, items, |item| MatchText {
            title: item.title(),
            all: item.match_text(),
            usage: usage(item.id()),
        });
        self.is_mixed = !query.trim().is_empty();
        self.rows.clear();
        if let Some(answer) = answer {
            self.rows.push(Row::Header(CALCULATOR_TITLE));
            self.rows.push(Row::Answer(Arc::new(answer)));
        }
        if self.is_mixed {
            if !ranked.is_empty() {
                self.rows.push(Row::Header(RESULTS_TITLE));
            }
            self.rows
                .extend(ranked.into_iter().map(|ix| Row::Item(items[ix].clone())));
        } else {
            // A blank query keeps the catalog's order: grouped by kind.
            let mut kind = None;
            for item in items {
                if kind != Some(item.kind()) {
                    kind = Some(item.kind());
                    self.rows.push(Row::Header(item.kind().section_title()));
                }
                self.rows.push(Row::Item(item.clone()));
            }
        }

        self.item_rows = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, Row::Answer(_) | Row::Item(_)))
            .map(|(row_ix, _)| row_ix)
            .collect();
        self.selected = kept.and_then(|id| self.position_of(&id));
        self.is_user_selection = self.selected.is_some();
        if self.selected.is_none() && !self.item_rows.is_empty() {
            self.selected = Some(0);
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Whether there is nothing to select: no answer and no items.
    pub fn is_empty(&self) -> bool {
        self.item_rows.is_empty()
    }

    /// Whether each row should name its kind.
    pub fn is_mixed(&self) -> bool {
        self.is_mixed
    }

    /// The selected row: an answer or an item.
    pub fn selected_row(&self) -> Option<&Row> {
        Some(&self.rows[self.selected_row_ix()?])
    }

    pub fn selected_item(&self) -> Option<&Arc<SearchItem>> {
        match self.selected_row()? {
            Row::Item(item) => Some(item),
            Row::Header(_) | Row::Answer(_) => None,
        }
    }

    /// The selected row's index in [`rows`](Self::rows).
    pub fn selected_row_ix(&self) -> Option<usize> {
        self.selected.map(|ix| self.item_rows[ix])
    }

    /// Moves the selection by `delta` items, stopping at either end.
    /// Returns whether it moved.
    pub fn select_by(&mut self, delta: isize) -> bool {
        let Some(last) = self.item_rows.len().checked_sub(1) else {
            return false;
        };
        let current = self.selected.unwrap_or(0);
        let next = current.saturating_add_signed(delta).min(last);
        let moved = self.selected != Some(next);
        self.selected = Some(next);
        self.is_user_selection |= moved;
        moved
    }

    /// Selects the item with `id`. Returns whether it is listed.
    pub fn select(&mut self, id: &ItemId) -> bool {
        let position = self.position_of(id);
        if position.is_some() {
            self.selected = position;
            self.is_user_selection = true;
        }
        position.is_some()
    }

    fn position_of(&self, id: &ItemId) -> Option<usize> {
        self.item_rows
            .iter()
            .position(|&row_ix| match &self.rows[row_ix] {
                Row::Item(item) => item.id() == id,
                Row::Header(_) | Row::Answer(_) => false,
            })
    }
}

#[cfg(test)]
mod tests {
    use hermit_calculator::AnswerKind;

    use super::*;
    use crate::applications;
    use crate::commands::OPEN_SETTINGS;

    fn items(titles: &[&str]) -> Vec<Arc<SearchItem>> {
        titles
            .iter()
            .map(|title| Arc::new(applications::placeholder(title)))
            .collect()
    }

    fn titles(results: &Results) -> Vec<String> {
        results
            .rows()
            .iter()
            .map(|row| match row {
                Row::Header(title) => format!("# {title}"),
                Row::Answer(answer) => format!("= {}", answer.value()),
                Row::Item(item) => item.title().to_string(),
            })
            .collect()
    }

    fn selected(results: &Results) -> Option<String> {
        results.selected_item().map(|item| item.title().to_string())
    }

    fn results(query: &str, items: &[Arc<SearchItem>]) -> Results {
        let mut results = Results::default();
        results.update(
            query,
            None,
            items,
            |_| 0.,
            &mut Ranker::new(),
            Selection::First,
        );
        results
    }

    fn answered(query: &str, value: &str, items: &[Arc<SearchItem>]) -> Results {
        let answer = Answer::new(AnswerKind::Math, query, value, None);
        let mut results = Results::default();
        results.update(
            query,
            Some(answer),
            items,
            |_| 0.,
            &mut Ranker::new(),
            Selection::First,
        );
        results
    }

    #[test]
    fn an_answer_is_listed_first_and_selected() {
        let results = answered("2+2", "4", &items(&["Files"]));
        assert_eq!(titles(&results), ["# Calculator", "= 4"]);
        assert!(!results.is_empty());
        assert!(matches!(results.selected_row(), Some(Row::Answer(_))));
        assert_eq!(selected(&results), None);
    }

    #[test]
    fn the_selection_moves_from_an_answer_to_the_items() {
        let mut results = answered("f1", "1 femtometer", &items(&["F1 Manager", "Firefox"]));
        assert_eq!(
            titles(&results),
            ["# Calculator", "= 1 femtometer", "# Results", "F1 Manager"]
        );
        assert!(results.select_by(1));
        assert_eq!(selected(&results).as_deref(), Some("F1 Manager"));
        assert_eq!(results.selected_row_ix(), Some(3));
        assert!(results.select_by(-1));
        assert!(matches!(results.selected_row(), Some(Row::Answer(_))));
    }

    #[test]
    fn a_blank_query_lists_every_item_under_its_kind() {
        let results = results("", &items(&["Files", "Firefox"]));
        assert_eq!(titles(&results), ["# Applications", "Files", "Firefox"]);
        assert!(!results.is_mixed());
        assert_eq!(selected(&results).as_deref(), Some("Files"));
    }

    #[test]
    fn a_blank_query_lists_each_kind_in_a_section_of_its_own() {
        let mut items = items(&["Files", "Firefox"]);
        items.push(Arc::new(SearchItem::from_command(OPEN_SETTINGS)));
        let results = results("", &items);
        assert_eq!(
            titles(&results),
            [
                "# Applications",
                "Files",
                "Firefox",
                "# Commands",
                "Hermit Settings"
            ]
        );
    }

    #[test]
    fn a_query_lists_ranked_results_and_selects_the_best() {
        let results = results("fire", &items(&["Files", "Firefox"]));
        assert_eq!(titles(&results), ["# Results", "Firefox"]);
        assert!(results.is_mixed());
        assert_eq!(selected(&results).as_deref(), Some("Firefox"));
        assert_eq!(results.selected_row_ix(), Some(1));
    }

    #[test]
    fn no_match_leaves_no_rows_and_no_selection() {
        let results = results("zzz", &items(&["Files", "Firefox"]));
        assert!(results.rows().is_empty());
        assert!(results.is_empty());
        assert_eq!(selected(&results), None);
    }

    #[test]
    fn moving_the_selection_skips_headers_and_stops_at_the_ends() {
        let mut results = results("", &items(&["A", "B", "C"]));
        assert!(!results.select_by(-1));
        assert_eq!(selected(&results).as_deref(), Some("A"));
        assert!(results.select_by(1));
        assert_eq!(selected(&results).as_deref(), Some("B"));
        assert!(results.select_by(10));
        assert_eq!(selected(&results).as_deref(), Some("C"));
        assert!(!results.select_by(1));
        assert_eq!(results.selected_row_ix(), Some(3));
    }

    #[test]
    fn a_rescan_keeps_the_selected_item() {
        let mut results = results("", &items(&["A", "B", "C"]));
        results.select_by(2);
        // "C" moves up when "A" is uninstalled.
        results.update(
            "",
            None,
            &items(&["B", "C"]),
            |_| 0.,
            &mut Ranker::new(),
            Selection::Keep,
        );
        assert_eq!(selected(&results).as_deref(), Some("C"));

        // Once it is gone too, the first item is selected.
        results.update(
            "",
            None,
            &items(&["B"]),
            |_| 0.,
            &mut Ranker::new(),
            Selection::Keep,
        );
        assert_eq!(selected(&results).as_deref(), Some("B"));
    }

    #[test]
    fn a_rescan_moves_a_default_selection_to_the_new_first_item() {
        // Opened before the scan finished: only commands were listed.
        let mut results = results("", &items(&["Hermit Settings"]));
        results.update(
            "",
            None,
            &items(&["Files", "Hermit Settings"]),
            |_| 0.,
            &mut Ranker::new(),
            Selection::Keep,
        );
        assert_eq!(selected(&results).as_deref(), Some("Files"));
    }

    #[test]
    fn a_new_query_selects_the_first_match() {
        let mut results = results("", &items(&["Alpha", "Beta", "Alphabet"]));
        results.select_by(2);
        results.update(
            "al",
            None,
            &items(&["Alpha", "Beta", "Alphabet"]),
            |_| 0.,
            &mut Ranker::new(),
            Selection::First,
        );
        assert_eq!(selected(&results).as_deref(), Some("Alpha"));
    }

    #[test]
    fn selects_an_item_by_id() {
        let mut results = results("", &items(&["A", "B"]));
        assert!(results.select(&ItemId::new(applications::KIND, "B")));
        assert_eq!(selected(&results).as_deref(), Some("B"));
        assert!(!results.select(&ItemId::new(applications::KIND, "Z")));
        assert_eq!(selected(&results).as_deref(), Some("B"));
    }
}
