use super::{
    App, Filter, Filters, FinishCard, GALLERY_ID, GallerySort, Message, PAGE, View, album,
};
use iced::{Task, widget::operation};
use sleeveleaf::catalog::Entry;
use std::{cell::OnceCell, collections::HashMap};

pub(super) struct GalleryState {
    pub(super) filters: Filters,
    pub(super) set: Option<String>,
    pub(super) sort: GallerySort,
    pub(super) page: usize,
    rows: OnceCell<Vec<GalleryPosition>>,
}

impl Default for GalleryState {
    fn default() -> Self {
        Self {
            filters: Filters {
                scope: Filter::Owned,
                ..Filters::default()
            },
            set: None,
            sort: GallerySort::Default,
            page: PAGE,
            rows: OnceCell::new(),
        }
    }
}

impl GalleryState {
    pub(super) fn invalidate(&mut self) {
        self.rows.take();
    }

    pub(super) fn reset_filters(&mut self) {
        *self = Self {
            sort: self.sort,
            ..Self::default()
        };
    }
}

// Keep indices into the current collection snapshot instead of copying
// printing metadata. A page is just a window into the ordered positions.
pub(super) struct GalleryPosition {
    pub(super) set: usize,
    pub(super) printing: usize,
    pub(super) finish: String,
    pub(super) language: String,
    quantity: u32,
    last_added_at: Option<i64>,
    reference_art: bool,
}

impl App {
    pub(super) fn gallery_state(&self, view: View) -> &GalleryState {
        match view {
            View::Collection => &self.collection_gallery,
            View::Deck => &self.deck_view.gallery,
            _ => &self.album_gallery,
        }
    }

    pub(super) fn gallery_state_mut(&mut self, view: View) -> &mut GalleryState {
        match view {
            View::Collection => &mut self.collection_gallery,
            View::Deck => &mut self.deck_view.gallery,
            _ => &mut self.album_gallery,
        }
    }

    pub(super) fn gallery_entries(&self, view: View) -> &[Entry] {
        match view {
            View::Deck => self
                .active_deck()
                .map_or(&[], |deck| deck.entries.as_slice()),
            _ => &self.copies,
        }
    }

    pub(super) fn invalidate_galleries(&mut self) {
        self.collection_gallery.invalidate();
        self.deck_view.gallery.invalidate();
        self.album_gallery.invalidate();
    }

    pub(super) fn restart_gallery(&mut self) -> Task<Message> {
        let state = self.gallery_state_mut(self.view);
        state.invalidate();
        state.page = PAGE;
        Task::batch([self.load_art(), Self::scroll_gallery_to_top()])
    }

    pub(super) fn scroll_gallery_to_top() -> Task<Message> {
        operation::snap_to(GALLERY_ID, operation::RelativeOffset::START)
    }

    pub(super) fn apply_gallery_filter(
        &mut self,
        update: impl FnOnce(&mut Filters),
    ) -> Task<Message> {
        update(&mut self.gallery_state_mut(self.view).filters);
        self.restart_gallery()
    }

    fn gallery_rows(&self, view: View) -> Vec<FinishCard<'_>> {
        let state = self.gallery_state(view);
        let copies = self.gallery_entries(view);
        let mut rows = match view {
            View::Collection | View::Deck => album::collection_cards(
                self.sets.iter().map(|set| &set.catalog),
                state.set.as_deref(),
                &state.filters,
                copies,
                &self.latest_additions,
                &self.faction_labels,
            ),
            View::Album => {
                let Some(catalog) = self.selected_catalog() else {
                    return Vec::new();
                };
                let empty = HashMap::new();
                album::finish_cards(
                    catalog,
                    &state.filters,
                    copies,
                    &self.latest_additions,
                    self.faction_labels.get(&catalog.code).unwrap_or(&empty),
                )
            }
            _ => return Vec::new(),
        };
        state.sort.apply(&mut rows, |row| {
            self.prices.finish_cents(row.printing, row.finish)
        });
        rows
    }

    pub(super) fn projected_gallery(&self, view: View) -> Option<&[GalleryPosition]> {
        if !matches!(view, View::Collection | View::Deck | View::Album) {
            return None;
        }
        let projection = &self.gallery_state(view).rows;
        let rows = projection.get_or_init(|| {
            let set_positions: HashMap<_, _> = self
                .sets
                .iter()
                .enumerate()
                .map(|(i, set)| (set.catalog.code.as_str(), i))
                .collect();
            self.gallery_rows(view)
                .into_iter()
                .filter_map(|row| {
                    Some(GalleryPosition {
                        set: *set_positions.get(row.catalog.code.as_str())?,
                        printing: row.printing_index,
                        finish: row.finish.to_owned(),
                        language: row.language.to_owned(),
                        quantity: row.quantity,
                        last_added_at: row.last_added_at,
                        reference_art: row.reference_art,
                    })
                })
                .collect()
        });
        Some(rows)
    }

    pub(super) fn visible_gallery_rows(
        &self,
        view: View,
        limit: usize,
    ) -> (usize, Vec<FinishCard<'_>>) {
        let Some(rows) = self.projected_gallery(view) else {
            return (0, Vec::new());
        };
        let visible = rows.iter().take(limit).filter_map(|row| {
            let catalog = &self.sets.get(row.set)?.catalog;
            Some(FinishCard {
                catalog,
                printing: catalog.printings.get(row.printing)?,
                printing_index: row.printing,
                finish: &row.finish,
                language: &row.language,
                quantity: row.quantity,
                last_added_at: row.last_added_at,
                reference_art: row.reference_art,
            })
        });
        (rows.len(), visible.collect())
    }

    #[cfg(test)]
    pub(super) fn album_cards(&self) -> Vec<FinishCard<'_>> {
        self.visible_gallery_rows(View::Album, usize::MAX).1
    }

    #[cfg(test)]
    pub(super) fn collection_cards(&self) -> Vec<FinishCard<'_>> {
        self.visible_gallery_rows(View::Collection, usize::MAX).1
    }

    #[cfg(test)]
    pub(super) fn deck_cards(&self) -> Vec<FinishCard<'_>> {
        self.visible_gallery_rows(View::Deck, usize::MAX).1
    }
}
