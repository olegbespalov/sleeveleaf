use super::{
    App, Filter, Filters, FinishCard, GALLERY_ID, GallerySort, Message, PAGE, View, album,
};
use iced::{Task, widget::operation};
use sleeveleaf::{
    catalog::{CardType, Catalog, Entry, Rarity, normalize},
    universe::UniverseFilter,
};
use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap, HashSet},
};

#[derive(Default)]
pub(super) struct CatalogFacets {
    pub(super) rarities: HashSet<Rarity>,
    pub(super) types: HashSet<CardType>,
    pub(super) tokens: bool,
    pub(super) colors: bool,
    pub(super) factions: BTreeMap<String, String>,
}

impl App {
    pub(super) fn cached_catalog_facets(&self) -> &HashMap<String, CatalogFacets> {
        self.catalog_facets.get_or_init(|| {
            let empty = HashMap::new();
            self.sets
                .iter()
                .map(|saved| {
                    let c = &saved.catalog;
                    let mut facets = CatalogFacets::default();
                    for p in &c.printings {
                        facets.rarities.extend(p.non_token_rarity());
                        facets.types.extend(&p.card_types);
                        facets.tokens |= p.token_status() == Some(true);
                        facets.colors |= p.colors.is_some();
                    }
                    for label in album::factions_by_number(
                        c,
                        self.faction_labels.get(&c.code).unwrap_or(&empty),
                    )
                    .into_values()
                    .flatten()
                    {
                        facets
                            .factions
                            .entry(normalize(label))
                            .and_modify(|saved| {
                                if label < saved.as_str() {
                                    label.clone_into(saved);
                                }
                            })
                            .or_insert_with(|| label.to_owned());
                    }
                    (c.code.clone(), facets)
                })
                .collect()
        })
    }
}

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

    pub(super) fn deck_gallery_ids(&self, view: View) -> Option<HashSet<&str>> {
        (view == View::Deck).then(|| {
            self.gallery_entries(view)
                .iter()
                .filter(|entry| entry.quantity > 0)
                .map(|entry| entry.printing_id.as_str())
                .collect()
        })
    }

    pub(super) fn gallery_catalogs<'a>(
        &'a self,
        deck_ids: Option<&HashSet<&'a str>>,
        universe: UniverseFilter,
    ) -> impl Iterator<Item = &'a Catalog> + Clone {
        self.sets
            .iter()
            .map(|saved| &saved.catalog)
            .filter(move |catalog| {
                if let Some(deck_ids) = deck_ids {
                    self.owned_printings
                        .printings(catalog)
                        .any(|p| deck_ids.contains(p.id.as_str()) && universe.accepts(p))
                } else {
                    self.owned_set_universes
                        .get(&catalog.code)
                        .is_some_and(|universes| {
                            universes.iter().any(|&u| universe.accepts_universe(u))
                        })
                }
            })
    }

    pub(super) fn keep_gallery_set_compatible(&mut self, view: View) {
        let state = self.gallery_state(view);
        let Some(code) = state.set.as_deref() else {
            return;
        };
        let deck_ids = self.deck_gallery_ids(view);
        if !self
            .gallery_catalogs(deck_ids.as_ref(), state.filters.universe)
            .any(|catalog| catalog.code == code)
        {
            self.gallery_state_mut(view).set = None;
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

    pub(super) fn extend_gallery(&mut self, view: View, page: usize) -> Task<Message> {
        if self.view != view || self.gallery_state(view).page != page {
            return Task::none();
        }
        let Some(rows) = self.projected_gallery(view) else {
            return Task::none();
        };
        if rows.len() <= page {
            return Task::none();
        }
        self.gallery_state_mut(view).page = page + PAGE;
        self.load_art()
    }

    pub(super) fn scroll_gallery_to_top() -> Task<Message> {
        operation::snap_to(GALLERY_ID, operation::RelativeOffset::START)
    }

    pub(super) fn apply_gallery_filter(
        &mut self,
        update: impl FnOnce(&mut Filters),
    ) -> Task<Message> {
        let filters = &mut self.gallery_state_mut(self.view).filters;
        let previous_type = filters.card_type;
        update(filters);
        if filters.card_type != previous_type {
            self.remove_unavailable_card_properties(self.view);
        }
        self.restart_gallery()
    }

    fn gallery_rows(&self, view: View) -> Vec<FinishCard<'_>> {
        let state = self.gallery_state(view);
        let copies = self.gallery_entries(view);
        let mut rows = match view {
            View::Collection | View::Deck => self.owned_printings.collection_cards_with_locations(
                self.sets.iter().map(|set| &set.catalog),
                state.set.as_deref(),
                (&state.filters, Some(&self.storage_locations)),
                copies,
                &self.latest_additions,
                &self.faction_labels,
            ),
            View::Album => {
                let Some(catalog) = self.selected_catalog() else {
                    return Vec::new();
                };
                let empty = HashMap::new();
                self.owned_printings.set_cards(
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
