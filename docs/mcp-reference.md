# MCP tool reference

[Connect a client and try a request](mcp.md)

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
- **`search_cards`** returns one row per collector number, available printings,
  their languages and finishes, and the matching owned copies. Pass a cached
  `set` (otherwise the original set or first cached set is used). In a
  partially cached set, results cover saved printings only. Combine `query` (collector number, English name,
  or printed name), `scope` (`all`, `owned`, `missing`), `rarity`,
  `card_type`, `color`, and `faction` (exact name, case-insensitive) or
  `no_faction`, and `artist` (exact credited name, case-insensitive, including
  face-specific credits). Pass `language` as a language code or custom label
  to return only copies actually owned in that language, case-insensitively.
  Use `tokens_only: true` instead of `rarity` to find catalog-confirmed
  tokens. Ordinary rarity filters exclude tokens. Rows include `is_token`
  (`null` if not known).
  Quantities and addition times then reflect only those copies. Catalog printing
  options remain available, and `scope: "missing"` has no matches with a language.
  Use `foils_only: true` to include only owned Foil and Etched copies, even
  when the same card also has nonfoil copies. It combines with other filters,
  including `language`, and returns no matches with `scope: "missing"`.
  For example, `{"collection":true,"language":"de","foils_only":true}`
  finds your German foils across sets. For collection and deck results,
  `storage_location` is the variant's saved text or null. Pass
  `storage_location: "blue binder"` to filter by a case-insensitive
  substring before pagination. Combine it with other filters.
  Use the optional `properties` object to add an exact, case-insensitive
  `subtype` or `keyword`, such as `"Time Lord"` or `"Flying"`.
  `mana_value`, `power` and `toughness` accept an inclusive range object
  with `min`, `max`, or both. Power and toughness also accept
  `"variable"` for a printed expression such as `"1+*"`. Unknown values
  never satisfy a filter. The type, subtype, power and toughness must match the
  same face. Mana value and keyword use the saved card-level values.
  For example, `{"collection":true,"properties":{"keyword":"Flying","mana_value":{"max":3},"power":{"min":2}}}`
  finds owned cards matching all three properties. The same filters work
  for decks and cached-set searches.
  Pass `universe: "magic"` for known Magic worlds, `"crossovers"` for
  known crossovers, `"unknown"` for unclassified printings, or a franchise
  key such as `"teenage_mutant_ninja_turtles"`, `"star_trek"`, or
  `"middle_earth"`. Omit it or use `"any"` to include all printings.
  To pick a matching set first, call `list_sets` with that universe.
  The same offline rules apply to the collection, decks, and cached-set
  searches. Each row returns `universe` (`"magic"`, `"crossover"`, or
  `"unknown"`) and its `franchise` key, or `null`.
  Use `next_offset` as `offset` to fetch the next page. The
  default page size is 20 and the maximum is 100. Results omit art, prices,
  and Oracle text.
  Use `set: ""` to search manual cards with no set code. Unknown collector
  numbers are returned as `null`.
  `set_url` links to the saved set album (on the response for set search and
  on each row for collection and deck search). It is `null` without a set
  code. Each row's `card_urls` maps its matching owned finishes to legacy
  local details links. The map is empty for unowned cards or cards without
  a set code or collector number. Use the exact `card_url` when available.
  For example, `{"scope":"missing","color":"blue","card_type":"instant_or_sorcery"}`
  lists missing blue instants or sorceries.
  Use `collection: true` to search only owned cards across all sets, newest
  additions first. Pass `set` to narrow the results or omit it to search all
  sets. All regular filters and pagination also work in collection mode,
  except `scope: "missing"`. Collection and deck results have one row per
  set, collector number, actual owned `language`, and `finish`.
  `owned_quantity`, `owned_copies`, and `last_added_at` (UTC Unix
  milliseconds, or `null` if unknown) describe that variant. `printing_id`
  and `display_name` identify the printing used for display. `release_year`
  is that printing's saved release year or `null`. `printings`
  lists catalog options for the finish, which can include unowned languages.
  `card_url` opens the exact language and finish, or is `null` when the set
  code or collector number is unknown. With an artist filter, only printings
  credited to that artist contribute to the row.
  Pass `release_year` as an integer to include only owned copies with that
  saved printing year. Use it with `collection: true` or `deck`.
  Collection and deck searches accept `name`, `price_asc`, `price_desc`,
  `quantity_asc`, `quantity_desc`, `year_asc`, `year_desc`, or `default`
  (newest additions) as `sort`. Name sorts by the gallery's display name.
  Quantity sorts by copies of the row's language and finish. Year sorts by
  the printing's release year, with unknown years last.
  Price sorting uses the selected source's saved per-copy quote for that row's finish,
  without a refresh. Unquoted rows come last in either direction and ties
  keep their default order. Sorting runs before pagination.
  Add `fuzzy: true` to a collection or deck search to use the offline desktop
  quick-search ranking. It tolerates a minor typo per word in English or cached printed
  names, and prioritizes exact names, collector numbers, and set-code/number
  pairs over partial and approximate names. Relevance comes first, with
  `sort` breaking ties. Filters, finish rows and pagination still apply.
  For example, `{"collection":true,"fuzzy":true,"query":"paepr lantern"}`.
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
- Use `preview: true` without a batch ID to review `copies_to_add`,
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
