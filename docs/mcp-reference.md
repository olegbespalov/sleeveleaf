# MCP tool reference

[Connect a client](mcp.md) · [Search cards](#search_cards) · [Card tools](#card-tools) · [Storage](#storage-tools) · [Decks](#deck-tools)

Both transports offer the same tools. Stdio (`--mcp`) works independently
of the **Enable local HTTP server** switch. HTTP binds to `127.0.0.1`,
requires an `Authorization: Bearer <token>` header, rejects browser-origin
requests, and stops when disabled or when Sleeveleaf closes.

The tools don't remove copies or change settings. Search returns data
without changing the collection. Add calls write immediately. Give each
new addition a fresh `batch_id` and retry that addition with the same ID
and unchanged input. A new ID means a new addition, even with identical cards.
The `initialize` response includes workflow guidance for agent runners.

## Read-only examples

- Latest owned cards across all sets. Call `search_cards` with
  `{"collection":true,"limit":5}`.
- Owned German copies across all sets. Call `search_cards` with
  `{"collection":true,"language":"de"}`.
- Find an owned set by name or code. Call `list_sets` with
  `{"query":"duskmourn"}`.
- Missing cards from a set. Load the full set in Sleeveleaf, then call
  `search_cards` with `{"set":"dsk","scope":"missing"}`. A partial set
  only returns cards Sleeveleaf has saved in its catalog.

## `search_cards`

Choose the scope first. **Omitting both `collection` and `deck` searches a
cached set**, which may include cards you don't own.

| Search | Example arguments | One result per |
| --- | --- | --- |
| Owned cards across sets | `{"collection":true}` | Set, collector number, language, and finish |
| Owned cards in a set | `{"collection":true,"set":"dsk"}` | Owned language and finish of each number |
| Named deck | `{"deck":"Travel deck"}` | Owned variant linked to that deck |
| Cached checklist | `{"set":"dsk","scope":"all"}` | Collector number |

A deck name is case-insensitive and implies `collection: true`. In either
owned mode, use `set` to narrow results or `set: ""` for cards with no set
code. Neither mode accepts `scope: "missing"`.

For a checklist, choose `scope` from `all`, `owned`, or `missing`. Without
a set code, Sleeveleaf uses the original set or the first cached set.
A partial catalog covers saved printings only. For example,
`{"set":"dsk","scope":"missing","color":"blue","card_type":"instant_or_sorcery"}`
lists missing blue instants or sorceries in that catalog.

### Shared filters

- `query` matches a collector number, English name, or saved printed name.
  `oracle_text` searches cached English rules offline, one face at a time,
  ignoring case and differences in whitespace. Use both to combine them.
  For example, `{"collection":true,"oracle_text":"draw a card","language":"de","foils_only":true}`
  finds German foils with that phrase in their English rules.
- `language` matches an actual owned language code or custom label,
  case-insensitively. `foils_only: true` includes only owned Foil and Etched
  copies. Both restrict quantities to the matching copies and return no
  matches with `scope: "missing"`. Catalog options can still include other
  languages.
- Combine `card_type`, `color`, and `rarity`. A single color also matches
  multicolor cards of that color. Use `tokens_only: true` instead of `rarity`
  for catalog-confirmed tokens. Ordinary rarity filters exclude tokens.
- `faction` and `artist` require exact, case-insensitive names. Faction
  includes local overrides. Use `no_faction: true` instead of a faction
  name to find unassigned cards. Artist includes face-specific credits.
- `universe` accepts `magic`, `crossovers`, `unknown`, or a franchise key
  such as `teenage_mutant_ninja_turtles`, `star_trek`, or `middle_earth`.
  Omit it or use `any` for all printings. Use the same filter with
  `list_sets` to find matching sets first.

### Card properties

Pass a `properties` object. The following search finds owned cards with
Flying, mana value up to 3, and power of at least 2.

```json
{
  "collection": true,
  "properties": {
    "keyword": "Flying",
    "mana_value": {"max": 3},
    "power": {"min": 2}
  }
}
```

`subtype` and `keyword` match exact names case-insensitively.
`mana_value`, `power`, and `toughness` accept inclusive ranges with `min`,
`max`, or both. Power and toughness also accept `"variable"` for printed
expressions such as `1+*`. Unknown values never satisfy a filter. Type,
subtype, power, and toughness must match the same face. Mana value and
keyword use the saved card-level values.

### Collection and deck options

- `storage_location` matches a case-insensitive substring such as
  `"blue binder"`. `release_year` takes an exact integer printing year.
- `sort` accepts `default` (newest additions first), `name` (display name),
  `quantity_asc`, `quantity_desc`, `year_asc`, `year_desc`, `price_asc`, or
  `price_desc`. Quantity counts only that language and finish. Year uses
  the printing's release year. Price uses the saved unit quote for that
  finish and selected source, without refreshing. Unknown years and missing
  quotes come last in either direction. Price ties keep the default order.
- `fuzzy: true` uses offline quick search. It tolerates a minor typo per
  word in English or saved printed names. Exact names, numbers, and set
  code/number pairs outrank partial and approximate names. Relevance comes
  first, with `sort` breaking ties. Try
  `{"collection":true,"fuzzy":true,"query":"paepr lantern"}`.

### Results and pagination

Filters and sorting apply before pagination. The response includes `cards`,
`total`, and `next_offset`. Pass a non-null `next_offset` as `offset` for
the next page. The default `limit` is 20 and the maximum is 100. Results
omit artwork, prices, and Oracle text.

- Each row includes `owned_quantity`, `owned_copies`, catalog `printings`,
  `is_token` (null if unknown), `universe` (`magic`, `crossover`, or
  `unknown`), and a `franchise` key or null. Unknown collector numbers
  are null. See [printing metadata](#printing-metadata).
- In collection and deck results, quantities, copies, and `last_added_at`
  (UTC Unix milliseconds or null) describe the row's `language` and
  `finish`. `printing_id` and `display_name` identify the displayed printing.
  `release_year` and `storage_location` are null when unknown. `printings`
  lists options for the finish, including unowned languages. An artist
  filter limits the row to printings credited to that artist.
- Use `card_url` on an owned variant to open the exact language and finish.
  It's null without a set code or collector number. The legacy `card_urls`
  map links by owned finish only and is empty for unowned cards or missing
  identifiers. `set_url` opens the saved album. It appears on each owned
  variant or at the top level for checklist searches and is null without
  a set code.

## Card tools

- **`list_sets`** lists sets with owned cards, optionally filtered by a
  case-insensitive name or code substring in `query` and by `universe`
  using the same values as `search_cards`. A set matches if at least one
  owned printing matches, and its estimate still covers all owned copies
  in that set. Each entry includes
  `set`, `set_name`, the known `release_year`, and the local album
  `set_url`. The `estimate` uses the selected source's saved prices and includes
  `amount`, `currency`, `date`, `priced_copies`, and `total_copies`, or is
  `null` if no copies have a quote. Use `sort: "price_asc"` or
  `sort: "price_desc"` for saved estimates and `sort: "year_asc"` or
  `sort: "year_desc"` for set release years. Sets with unknown values go
  last in either direction. The default is name order. This tool doesn't
  load new sets or refresh prices.
- **`find_printings`** looks up a plain card `name` on Scryfall without
  requiring a set or changing the collection. Pick a printing using its
  `set`, collector number, language, and supported finishes. If `has_more`
  is true, pass the next `page`. Use the printing's `release_year` and
  Scryfall `image_url` to distinguish editions. Either can be `null` when
  unavailable. The tool supplies the URL without downloading the image.
  Results also include `rarity`, `is_token`,
  `card_types`, and `colors`. Unknown values are `null`, while `[]` for colors
  means colorless. The source rarity is returned even for tokens. When price sync is enabled,
  the configured source may return `cardmarket_trend` (EUR) or `scryfall_usd` (USD).
  Each saved quote includes `finish`, `cents` in that currency, `currency`,
  and snapshot `date`. The tool does not refresh the price source. It requires a
  connection for the printing search.
- **`add_printing`** saves one reviewed printing and its copies without
  loading a full set. Take `set` and the selected printing's `printing_id`
  from `find_printings`. Pass `set`, a new UUID as `batch_id`, and an
  `entry` with `printing_id`, actual `language`, `finish` and
  `quantity`. Pass an optional top-level `storage_location` to save a
  location in the same transaction as the copies and any deck link.
  Omit it or pass blank text to keep the current location. An uncached
  printing ID is verified on Scryfall. When
  Cardmarket sync is on, the tool also tries to fill a missing Cardmarket ID
  from the exact English
  printing. A failed price lookup never blocks the addition. Retry with
  the same batch ID and input to avoid adding copies twice.
- **`refresh_card_price`** takes a cached `set`, `printing_id` and `finish`.
  With price sync enabled, it returns the selected finish's dated quote from
  the configured source, or `null` if unavailable. For Cardmarket it accepts
  `nonfoil` or `foil`, can fill a missing product ID, and returns `cardmarket_trend`.
  For Scryfall it also accepts `etched` and returns `scryfall_usd`. The status is
  `quoted`, `no_quote`, `unmatched` (Cardmarket only), or `sync_disabled`.
  The tool never downloads a price snapshot, changes settings, or adds copies.
- **`add_manual_cards`** saves an offline batch of reviewed cards, including
  across multiple sets. It can start a new collection and makes no network
  requests. Pass a new UUID as `batch_id` and an `entries` array with
  `name`, actual `language`, `finish` (`nonfoil`, `foil`, or `etched`),
  and `quantity`. Each row can include `set` (set code), `set_name` (when a
  code is supplied), and `collector_number`. Omit unknown fields instead of
  guessing. The entire batch succeeds or none is added. Reusing the same
  UUID and entries does not add copies twice.
- **`import_collection_csv`** adds reviewed copies from inline Sleeveleaf CSV
  content using the same offline rules as Settings. Pass the text in `csv`
  and a new UUID in `batch_id`. It returns `status`, `batch_id`, and the input
  totals `positions` (rows) and `copies`. Retry with the identical text and
  batch ID to avoid adding copies twice. The tool does not read client file
  paths or change settings.
- **`list_related_cards`** takes the `set`, `collector_number`, and owned
  `finish` from a search result, plus an optional actual owned `language`.
  The `variants` array lists other owned language/finish pairs for that same
  set and number, each with `language`, `finish`, `quantity`, and a local
  `card_url` that opens that exact pair. If no language is given and several
  are owned in the source finish, all those languages are included. A source
  language that is not owned in the requested finish returns no results.
  The separate `cards` array lists related cards across the entire
  collection using saved catalog data only. Each matching printing includes
  its name, set, collector number, `release_year` (`null` if unknown),
  `card_urls` by owned finish, and a
  `relation` of `other_printing`, `token`, `token_source`, `meld`, or
  `linked`. The current printing, unowned targets, and guessed name
  matches are excluded. An unowned source or no known match returns an
  empty list. Other printings are newest first, with unknown years last.
  The result includes every match, independently of the desktop preview.
- **`add_cards_by_number`** adds one batch across sets. Pass `entries` with
  `set`, `collector_number`, actual `language`, `finish` (`nonfoil`, `foil`,
  or `etched`), and positive
  `quantity`. Collector numbers are strings so suffixes survive. Sleeveleaf
  first uses the shared cache. It fetches a set reference if a required
  match is missing from an incomplete or uncached set. A complete catalog
  without the requested localization can supply a token's unique English
  reference if it supports the requested finish. Sleeveleaf keeps the actual
  language on the copy and includes `reference_language` on that result.
  - Put confirmed copies without a catalog match in optional `manual_entries`.
    They use the fields of `add_manual_cards` and share the same transaction
    and optional deck. The combined limit is 1,000 rows. `entries` can be `[]`
    when the batch contains manual rows.
  - To save, pass a fresh UUID as `batch_id`. `added` returns `copies_added`
    across both lists, `positions` for the numbered matches, and
    `manual_entries` with the submitted manual rows when present. Numbered
    positions include `quantity` added by numbered rows, `owned_quantity`
    after the entire batch, and `card_url`. Repeated numbered positions are
    combined. An identical retry returns `duplicate` and `copies_added: 0`.
    Keep the same batch ID, both lists, and deck on retry.
  - Each numbered position includes the catalog `rarity` and `is_token`
    (`null` when unknown). Count physical tokens separately from rarities.
    On save, `unit_price` gives the saved `cents`, `currency`, `date`, and
    `finish` for one copy, or `null` without a quote. Use it to compare
    variants regardless of quantity. The batch `estimate` uses only added
    copies. It includes `amount`, `currency`, `date`, `priced_copies`, and
    `total_copies` (including manual rows), or is `null` if none are priced.
    Both use the selected market without refreshing prices.
  - Pass `preview: true` to get `preview` with `copies`, resolved `positions`,
    and any `manual_entries` without adding copies or creating a deck. A
    preview can still download and cache catalog references. No batch ID is
    needed.
  - `needs_review` means zero copies were added. `issues` lists only affected
    rows by one-based `row`, submitted `entry`, and `reason`. Reasons include
    `set_not_found`, `catalog_unavailable`, `number_not_found`,
    `language_not_found`, `finish_not_available`, and `ambiguous`.
    `invalid_manual_entry` identifies an invalid manual row, with its index
    in `manual_entries` and `input: "manual_entries"`. Correct unresolved rows
    before saving. Supply a manual row only for a confirmed physical copy.
- **`add_cards`** writes a batch from one cached set to the collection.
  Every printing in the batch must already be saved locally. Pass the
  `set` and `printing_id` values from `search_cards`, a new UUID as
  `batch_id`, and an `entries` array with `printing_id`, `language`,
  `finish`, and `quantity`
  for each row. Use the actual language of the owned copy, even if it is not
  in the catalog. Only finishes offered by the printing are accepted. If
  retrying, send the same batch ID and entries to avoid adding copies twice.
  New batches acknowledge identical retries even if an exact localization has
  been cached since the first submission.

## Storage tools

- **`set_storage_location`** takes `set`, a `position` with `printing_id`,
  actual `language`, and `finish` from an owned search result, and
  `storage_location`. Pass null or blank text to clear. Use an empty set
  code for a manual card with no known set. It returns the saved value.
- **`organize_cards_by_number`** saves one location for a batch of variants
  identified by the agent. Pass `storage_location` (up to 160 characters),
  a new UUID as `batch_id`, and rows in `entries`. Each row has a `card`
  with `set`, `collector_number`, `language`, `finish`, and positive
  `quantity`. Wrap confirmed cards without a catalog match the same way in
  `manual_entries`, using the `card` fields of `add_manual_cards`.
  The combined limit is 1,000 rows. Use `entries: []` for a manual-only batch.
  Set `mode: "add"` on rows that are explicitly new copies. The default,
  `"reconcile"`, adds only the difference when the observed quantity is
  greater than the owned quantity. Repeated rows of the same variant are
  summed, and explicit additions are counted after reconciliation.

  Use `preview: true` without a batch ID to review `copies_to_add`,
  previous locations, and projected quantities. Save returns `organized`,
  the total `copies_added`, and a `positions` array with per-variant
  `storage_location`, `copies_added`, `owned_quantity`, and `card_url`
  where available. `needs_review` identifies unresolved rows, with no
  inventory or location changes. A retry of the original request gets
  `duplicate` and leaves any later storage edits in place.

## Deck tools

- **`add_printing`**, **`add_cards`**, **`add_cards_by_number`**, and **`add_manual_cards`** accept an
  optional top-level `deck` name for the whole call. The same addition
  records the copies and links their exact positions to that deck, creating
  it if needed. If a batch fails, nothing is added and no deck is created.
  Retry with the same UUID, entries and deck. Omitting `deck` leaves deck
  membership unchanged.
- **`list_decks`** returns `decks` with stable `id` values, display names,
  `sets` as code/name pairs, and copy-based `counts`. Empty decks are included.
  The counts include `copies`, `by_type`, `by_rarity`, `by_color`, and separate
  totals for tokens, multicolor, colorless, and unknown metadata. Maps omit
  categories with zero copies. An unrecorded set has a null code and name.
  The `estimate` is null without saved quotes. Otherwise it includes a decimal
  `amount` string, `currency` (EUR or USD), snapshot `date`, and `priced_copies` and
  `total_copies` so clients can distinguish partial totals.
- **`create_deck`** takes a `name` and returns the deck's `id` and `name`
  without adding copies. Deck name lookup is case-insensitive.
- **`edit_deck`** takes `deck_id` and an `edit` object. Use
  `{"action":"rename","name":"Travel deck"}`, `{"action":"delete"}`, or
  `{"action":"attach","positions":[{"printing_id":"…","language":"en","finish":"nonfoil"}]}`.
  Use `detach` in place of `attach` to remove links. Attaching requires exact
  owned positions from `owned_copies`. A position includes all of its copies
  and can be linked to more than one deck. Edits never change copy counts.
  Renaming to a name used by another deck is rejected.
- Pass `deck: "Travel deck"` to **`search_cards`** to search only its owned
  positions, with the same filters, sorting, and pagination as
  `collection: true`. `scope: "missing"` is not supported in a deck.
  An open desktop window also picks up changes made through MCP.

## Printing metadata

`find_printings` and `search_cards` include `artists` (a list of credits
with `name` and, when available, `face`) and `release_year` for each
printing. Unknown credits are `[]` and an unknown release year is `null`.
Both tools also return `mana_costs` per printing, an ordered array of
Scryfall mana notation for each face. An empty string represents a face
without a mana cost. `"{0}"` is an explicit zero cost and `null` means the
metadata has not been saved or supplied.
`search_cards` also returns a cached `set_release_year` or `null` beside
the set name. The set and printing years are separate metadata.
Both tools include a per-printing `classification` object, or `null` when
uncached. Its known fields include a numeric `mana_value`, `oracle_id` for
grouping reprints, `color_identity`, `keywords`, ordered `faces` with
canonical type lines, derived supertypes and subtypes, printed
`power` and `toughness` as strings, and `treatment`
with layout, set type, frame, border, frame effects, full art, promo types
and reprint information. Omitted values are unknown, not zero, empty or
false. A reversible layout can carry its Oracle ID and mana value per face.
