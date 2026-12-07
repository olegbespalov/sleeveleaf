# Sleeveleaf

<img src="assets/brand/sleeveleaf.svg" alt="Sleeveleaf logo" width="80" height="80">

A quiet, local collection for paper Magic cards. Sleeveleaf keeps your cards on
your computer and uses Android as a camera and outbox, not as a second catalog.
There are no accounts, cloud sync, or services that keep running after the app
closes.

## Desktop

Build and open the native Iced application with:

    cargo run --locked

Use a recent stable Rust toolchain and a working C toolchain for bundled SQLite.
On Windows use an MSVC Rust toolchain. On macOS install Xcode Command Line Tools.
On Linux a working Wayland or X11 desktop is required. Click the sun or moon
to the right of **About** to switch between light and dark. Sleeveleaf remembers
your choice. Choose **System** under **Settings → Appearance** to use the
desktop preference detected at startup.
The same **Appearance** section lets you choose the interface language and
adjust the base font size from 14 to 20 (default 16). Headings, labels, and
inputs scale together without zooming the card artwork. Use **Ctrl + Plus**
(or **Ctrl + =**) to increase the font size and **Ctrl + Minus** to decrease it.

1. On the first screen, search by card name. Find the printing by set,
   collector number, and language. Results include icons for known rarity,
   types, and colors. The selected printing determines the copy's language.
   To switch languages, choose **Change printing** and select another result.
   Use the **Foil** switch when the printing has both ordinary and Foil
   copies, or select a finish if the choices include Etched. If price sync is
   enabled, review the saved Cardmarket Trend for the selected finish. Then choose
   **Add to collection**. Searching for new printings requires
   Internet access. The **Collection** screen keeps purchases and pulls
   together regardless of set. Use **Add cards** to look up another printing.
   The collection uses the same gallery, search, and card filters as a set
   album. Choose **Any set** to limit the gallery to one set or to cards with
   no set recorded. Each tile groups copies of a collector number and finish
   within its set. The copy count appears in the upper-left corner of the
   image. Rounded tabs beside the art show rarity (or a **T** for a token),
   types, and Etched. Name lookup includes paper tokens.
   The header above the art puts the card's name on the left and its saved
   mana symbols on the right, with separate costs for each face. Below the
   art, collection tiles show the set name and its release year. On the next
   line, both galleries show the saved Cardmarket Trend per copy for the
   selected finish as a plain amount when available. Hover over it to see the date.
   A set album shows the set's year in its heading.
   Foil is shown by the iridescent outline
   and labeled in card details. Rare cards have a gold outline and Uncommon
   cards have a silver outline. In light
   mode the outlines are static, with a fixed iridescent tint for Foil. In
   dark mode they glow, and Foil copies have an iridescent sweep even on
   metallic outlines. These dark-mode accents animate while you hover over
   gallery artwork and continuously while card details are open. Newest
   additions appear first by default, including when you add another copy of
   that finish. Older copies with no recorded date appear last. Search comes
   first in the filter bar and the sort menu comes last. Sort by name, by
   the number of matching copies of each finish, or by the saved Cardmarket
   Trend per copy for that finish. Cards without a quote come last in both
   price directions. Set albums use collector number as their default order.
   Choose **Add manually** on either add screen to save a card offline.
   Enter the name, actual language, finish and quantity. The set code and
   collector number can be left blank when unknown. Sleeveleaf uses an
   unambiguous exact match in the existing catalog when it has one. Otherwise
   the card keeps its entered details without importing artwork, Oracle text
   or prices. Loading a set later preserves these copies without guessing at
   a catalog match.
2. Open **Sets** to see the cards you own in a set. Both the collection and
   set galleries show only owned cards, with a separate entry for each owned
   finish. The set list shows the release year when known and sorts by name,
   year or completion, with unknown values last. The list and the set album
   show the same completion percentage. Progress counts distinct paper
   collector numbers, not language copies or finishes. Sleeveleaf fetches
   missing collector-number metadata in the background and saves it for offline
   use. Until the set size is known, it shows the owned count without guessing
   a percentage. To prepare a set for offline batch entry or Android scanning,
   enter its code (for example, **DSK**) and choose **Open set**. This caches
   the full reference catalog without adding any copies.
   The collection and set summaries
   show unique cards (one per set and collector number), all copies, and
   foil copies (including Etched). Their breakdowns count owned copies by
   type, rarity, tokens, color, and actual owned language regardless of filters.
   Tokens have their own count outside the ordinary rarities and still count
   toward their card types. Hover over a summary icon
   to see its category. A multi-type card counts toward each of its types.
   A multicolor card counts only under Multicolor, and cards with no saved
   color metadata are counted separately from colorless cards.
   Choose **Tokens** in the rarity menu to show only tokens. It combines
   with type, color, faction, language and search like the other gallery filters. Language
   filters both gallery and detail counts to copies actually owned in that
   language, including manual language labels. A card matches the types on either face.
   Single-color choices include multicolor cards of that color, and use card
   colors rather than Commander color identity. Set progress remains unchanged.
   If a set was saved before filters were added, use the refresh icon next to
   the filters once while online. This fills in available metadata without
   changing your collection.
3. In a fully loaded set's **Add cards**, choose the language and finish once, then enter a printed
   title or collector number. Review the rows and choose **Save batch**.
   Manually selected languages keep the chosen reference printing and are
   stored on the owned copy.
4. Supported Scryfall emblems identify factions such as Ravnica guilds and
   Tarkir clans. A missing emblem does not imply a faction. In card details,
   choose **⋯ → Custom faction** to override it for that collector number
   across languages and finishes. Clear the label and save to restore the
   catalog value.
5. In card details, choose **⋯ → Add note** for a plain-text note specific to
   that set, collector number, and finish. Saved notes appear below the copy
   count. Use **Edit note** to change one, or clear the text and save to
   remove it. Notes stay in the local desktop database and are not shared
   with the Android scanner or exposed through MCP.
6. Open **Decks** to create a named group of cards, even before adding any.
   The list shows each deck's copy count, sets, types, rarities, and colors.
   Open a deck to browse its cards with the same search and filters as the
   collection. Filters do not change the summary. Choose a deck on the
   printing review, manual add, or set batch screen to add the cards to both
   the collection and that deck. For a card you already have, use **Add to
   deck…** beside its copy count in card details. From a deck's card details,
   **Remove from deck** only removes the link. Decks refer to an exact printing,
   language, and finish and always show all the copies you own of that position.
   The same position can appear in more than one deck. Deleting a deck leaves
   the collection untouched.

Card details include the printing's **artist credits** (by face when supplied),
**release year**, and English **Oracle text** from Scryfall, separate from the
language of the owned printing. The year and artist sit beneath the image.
Oracle text shows mana and game symbols inline, like on a card. Unrecognized
symbols remain in braces, and the original rules text is kept unchanged.
The **Card metadata** section also shows the mana value, canonical type line
for each face, keywords, Commander color identity, and printing traits such
as frame effects, full art, promos, and reprints. These are catalog facts,
not properties inferred from the art, actual card colors, or owned finish.
The saved mana cost also appears next to the card name, using the same
symbols as the galleries.
Click an artist to browse their cards in the current set album or across
the whole collection. Clear the artist chip to return to an unfiltered artist
view, or refine it with the other filters. These details and the gallery mana
costs are cached on the desktop. Use the refresh icon on a card to update only that printing,
or the icon in **Settings → Card data** to refresh the saved printings of the
current set. Refresh fills missing details immediately and asks before
replacing a saved value that differs. It does not change owned copies or
custom faction labels. Unknown artist credits and release years stay unset.
Refreshing one printing or a partially loaded set requests only the selected
cached IDs and matching English references. Loading a full set retains known
details when the source omits those fields. Adding a batch from a loaded set,
including an Android import, does not request card metadata from Scryfall.
On startup, the desktop can fill missing mana costs, classification, and set
years for owned paper printings in the background. It uses exact printing IDs
and the set's own Scryfall record, makes no changes to inventory, and keeps
saved values.
If offline, existing metadata remains available and missing fields can fill
on the next launch or when you refresh card data. These details are not part
of the Android sync index.

The database and image cache follow per-user system directories. Saved copies
remain editable offline. Use a fully loaded set to add batches offline.
Individual cards can also be added offline with **Add manually**. Card images
already cached can be viewed without a connection.

Earlier development databases with a single-set catalog are upgraded on first
open by the desktop or stdio MCP. The upgrade keeps the original default set,
prefers newer cached details, and leaves inventory and receipts unchanged.

### Application icon

The original [SVG](assets/brand/sleeveleaf.svg) is the source for the desktop
[PNG](assets/brand/sleeveleaf.png), the scanner header, and the Android adaptive
launcher icon. After changing the SVG, run `python3 scripts/generate-brand-assets.py`
with ImageMagick installed. Normal builds use the checked-in assets.

For a Linux installation, put the `sleeveleaf` executable on the desktop
session's PATH, install
`packaging/linux/io.sleeveleaf.Sleeveleaf.desktop` in the XDG data directory's
`applications/` folder, and install the SVG as
`icons/hicolor/scalable/apps/io.sleeveleaf.Sleeveleaf.svg` under that same
data directory. The desktop entry supplies the launcher and dock icon on
Wayland.

### Open a card or set from a link

On Linux, the desktop entry also handles `sleeveleaf://` links. After
installing it, run `xdg-mime default io.sleeveleaf.Sleeveleaf.desktop x-scheme-handler/sleeveleaf`
if your desktop has not already selected Sleeveleaf as the handler.

- `sleeveleaf://set/dsk` opens the saved DSK album.
- `sleeveleaf://card/dsk/123/foil` opens the owned Foil finish of collector
  number 123 in DSK. Use `nonfoil`, `foil`, or `etched`. Percent-encode
  special characters in the collector number.

Links work with your local collection and do not add copies or import
unloaded sets. They open in the running desktop window when a Linux session
bus is available, or launch Sleeveleaf if it is closed. If a chat client
does not pass the link to your desktop, use
`xdg-open 'sleeveleaf://set/dsk'` or pass the quoted URL as the first argument
to the Sleeveleaf executable.

### Transfer the collection as CSV

Use **Settings → Collection data** to export or import a UTF-8, comma-separated
file. Export always includes every owned position (printing, actual language,
and finish), regardless of the current gallery filters. The file is for
inventory transfer, not a full database backup. Decks, notes, faction labels,
prices, dates, art, and cached card details are not included.

Use an export as a template. Required columns are `name`, `language`, `finish`,
and `quantity`. Optional columns are `set`, `set_name`, `collector_number`, and
`scryfall_id`. Columns can appear in any order. Keep unknown fields blank.
A Scryfall ID or set name requires a set code. Use `nonfoil`, `foil`, or
`etched` for the finish, a positive whole number for quantity, and a language
code or custom label. For example:

    name,set,collector_number,language,finish,quantity
    "Lantern, Example",demo,47a,de,foil,2

Import works offline and shows totals before saving. It reuses an exact
cached printing by ID, or an unambiguous cached match when the ID is omitted.
When the printing is not cached, the copy is saved as a manual entry with the
provided fields. A new import adds quantities to matching positions and
does not replace existing copies. Importing the same file again from Settings
adds those copies again. If a row cannot be saved, none of the file is applied.
The desktop file limit is 32 MiB.

### Work with agents over MCP

**Settings → Agent access (MCP)** can start a local
[Streamable HTTP server](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#streamable-http).
It is off by default. Choose a port (the default is `8765`), enable it, and
copy the URL and token into a trusted MCP client. The client must send
`Authorization: Bearer <token>`. The server binds to `127.0.0.1`, rejects
browser-origin requests, and stops when disabled or when Sleeveleaf closes.
The port, enabled preference, and locally generated token are saved.

Alternatively, build with `cargo build --locked` and register the absolute
path to the `sleeveleaf` executable
(`target/debug/sleeveleaf`, or `target/debug/sleeveleaf.exe` on Windows) as a
[stdio server](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#stdio)
with the single argument `--mcp`. The client launches it on
demand under the same user account as the desktop app. It uses the same local
database and needs no running window or network listener. An
already open desktop window picks up newly added copies automatically.
The Settings switch only controls HTTP. An explicit `--mcp` launch works
independently, and both transports offer the same tools.

- **`find_printings`** looks up a plain card `name` on Scryfall without
  requiring a set or changing the collection. Pick a printing using its
  `set`, collector number, language, and supported finishes. If `has_more`
  is true, pass the next `page`. Results also include `rarity`, `is_token`,
  `card_types`, and `colors`. Unknown values are `null`, while `[]` for colors
  means colorless. The source rarity is returned even for tokens. When price sync is enabled,
  the configured source may return `cardmarket_trend` (EUR) or `scryfall_usd` (USD).
  Each saved quote includes `finish`, `cents` in that currency, `currency`,
  and snapshot `date`. The tool does not refresh the price source. It requires a
  connection for the printing search.
- **`add_printing`** saves one reviewed printing and its copies without
  loading a full set. Pass `set`, a new UUID as `batch_id`, and an `entry`
  with `printing_id`, actual `language`, `finish` and `quantity`. An
  uncached printing ID is verified on Scryfall. When Cardmarket sync is on, the
  tool also tries to fill a missing Cardmarket ID from the exact English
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
  Use `next_offset` as `offset` to fetch the next page. The
  default page size is 20 and the maximum is 100. Results omit art, prices,
  and Oracle text.
  Use `set: ""` to search manual cards with no set code. Unknown collector
  numbers are returned as `null`.
  `set_url` links to the saved set album (on the response for set search and
  on each row for collection and deck search). It is `null` without a set
  code. Each row's `card_urls` maps its matching owned finishes to exact
  local details links. The map is empty for unowned cards or cards without
  a set code or collector number. Share these URLs as returned.
  For example, `{"scope":"missing","color":"blue","card_type":"instant_or_sorcery"}`
  lists missing blue instants or sorceries.
  Use `collection: true` to search only owned cards across all sets, newest
  additions first. Pass `set` to narrow the results or omit it to search all
  sets. All regular filters and pagination also work in collection mode,
  except `scope: "missing"`. Collection results have one row per set, number
  and owned finish, with `set`, `set_name`, `finish` and `last_added_at`
  (UTC Unix milliseconds, or `null` if unknown). Quantities, copies and
  printing options in each row are for that finish. With an artist filter,
  only printings credited to that artist contribute to a collection row.
  With `collection: true`, `sort` accepts `name`, `price_asc`, `price_desc`,
  `quantity_asc`, `quantity_desc`, or `default` (newest additions). Name sorts
  by the gallery's display name. Quantity sorts by matching copies of that finish.
  Price sorting uses the saved per-copy Trend quote for that row's finish,
  without a refresh. Unquoted rows come last in either direction and ties
  keep their default order. Sorting runs before pagination.
- **`add_cards`** writes a batch from a cached set to the collection. Pass the `set` and
  `printing_id` values from search, a new UUID as `batch_id`, and an
  `entries` array with `printing_id`, `language`, `finish`, and `quantity`
  for each row. Use the actual language of the owned copy, even if it is not
  in the catalog. Only finishes offered by the printing are accepted. If
  retrying, send the same batch ID and entries to avoid adding copies twice.
  New batches acknowledge identical retries even if an exact localization has
  been cached since the first submission.

#### Decks over MCP

- **`add_printing`**, **`add_cards`**, and **`add_manual_cards`** accept an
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

Only register the server in a client you trust to read and add to your
collection and manage your decks. The tools do not remove copies or change
settings.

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
canonical type lines and derived supertypes and subtypes, and `treatment`
with layout, set type, frame, border, frame effects, full art, promo types
and reprint information. Omitted values are unknown, not zero, empty or
false. A reversible layout can carry its Oracle ID and mana value per face.
These fields are returned as data and do not add new search parameters yet.

### Optional prices

In **Settings → Prices**, choose **Cardmarket Trend (EUR)** or **Scryfall estimate (USD)**.
Cardmarket is the default price source and **Sync prices** is off by default.
Scryfall's USD estimates come from its public Default Cards bulk export, not
from an exchange-rate conversion. Scryfall quotes match exact paper printing
IDs and may not cover localized printings absent from that export. Cardmarket
can quote nonfoil and foil, and Scryfall can also quote etched when available.
Neither source gives a price for a particular condition or seller. A missing
quote is not zero and never falls back to the other market.

When sync is enabled, the open application attempts one automatic update per
source per 24 hours. It keeps the latest successful snapshot from each source
locally, including quotes for cards not yet in the collection. Adding copies
does not download the snapshot again. Switching sources selects that source's
saved prices immediately. Disabling sync keeps both caches and stops starting
new price checks.
Next to the copy count, **Collection** shows the total estimated value using
the latest saved price guide. The deck and set lists and their galleries
show the same estimate for their own copies, independently of filters.
Card details show one saved price, its source, and its date for the selected
finish when a quote is available. Use **⋯ → Refresh price** in card details
when sync is on. This can check the selected source before the next automatic
update and fills in a missing product ID when using Cardmarket. Sleeveleaf uses
conditional requests for Cardmarket when available and only fetches a new
Scryfall export when its published download changes. Repeated checks are spaced
apart and server retry delays are respected.
The action does not change the printing, language, finish, or quantity of
the owned copy. Estimates are independent of search and filters. Copies
without a quote for their finish are excluded, with coverage shown when the
total is partial.

## Android companion

Build from the Android directory using the checked-in Gradle Wrapper, JDK 21,
Android SDK Platform 36 and Build Tools 36.0.0:

    cd android
    ./gradlew ktlintCheck lintDebug assembleDebug testDebugUnitTest

1. On the computer, open a fully loaded set, choose **Receive from Android**, then select the private LAN
   address if the computer has more than one, and start receiving.
2. On Android, scan the pairing QR. This copies a small reference index for the
   current set, without card art, prices, or manually entered printings. It
   does not expose the desktop inventory.
3. Photograph and review cards one at a time. The scanner reads the collector
   number, and uses the title as a second signal for English and German.
   Labels and finishes are editable. A card photograph is only held in memory
   while it is being recognized and reviewed.
4. Send the batch while both devices are on the same local network. If the QR
   expired, reopen receiving and pair with a fresh code. A batch that is
   waiting for confirmation stays on Android and can be retried safely.

The receiver starts only on request, binds to the selected private IPv4
interface, and stops when the receiving screen closes or after ten minutes.
The QR embeds the TLS certificate fingerprint and a temporary bearer token.
Only a versioned catalog index and batch submission are exposed. A submitted
batch is committed with its UUID in the same SQLite transaction. Repeating the
same submission returns the same acknowledgement without increasing counts.

## Localization

English is the first-launch language. On desktop, open **Settings →
Appearance → Interface language**. In the Android scanner, use **Interface
language** on the main screen.
Choose English, Deutsch, or Русский. The choice applies immediately and is
remembered separately on each device. On Android 13 and later, it is also
available in Android's per-app language settings.

Desktop strings use Fluent catalogs in `locales/` with per-message fallback
to English. Android uses string and plural resources in `values`, `values-de`,
and `values-ru`. The interface language does not change card names, Oracle text,
owned languages, or search and scanner matching. Data keys and network fields
are not localized.

## Verification

    cargo fmt --check
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked --all-targets

Run the Android checks from `android/` using the Gradle wrapper:

    ./gradlew ktlintCheck lintDebug assembleDebug testDebugUnitTest

Use `cargo fmt` and `./gradlew ktlintFormat` to fix formatting. The same checks
run in CI and fail on warnings from Clippy, the Kotlin compiler, and Android
Lint. Android dependency-update suggestions remain informational.
Clippy adds rules for panic-prone code, potentially lossy casts, and discarded
futures without enabling blanket `pedantic` rules. Tests can use direct fixture
access and fail-fast assertions. Keep any necessary lint suppression local and
state why it is safe. Do not mask the existing code with a lint baseline.

The optional public-source smoke tests request the Scryfall catalog and official
price exports. The USD check downloads the Scryfall bulk card file:

    cargo test public_sources_smoke -- --ignored --nocapture
    cargo test public_scryfall_usd_smoke -- --ignored --nocapture

On a running Android emulator, run the on-device OCR and localization smoke
tests with `cd android && ./gradlew connectedDebugAndroidTest`. The external
reference-image and paired-desktop tests run only when their fixtures are
provided.

The CI configuration builds and tests Linux, Windows, macOS Apple Silicon,
macOS Intel and Android without creating releases. A successful build alone
does not replace checking the window on each desktop or testing a real camera.

## Sources and notices

Sleeveleaf is unofficial Fan Content permitted under the [Fan Content Policy](https://company.wizards.com/en/legal/fancontentpolicy).
Not approved or endorsed by Wizards. Portions of the materials used are
property of Wizards of the Coast. © Wizards of the Coast LLC.

Open **About** just before the theme switcher for the app version, an overview
of local agent access, credits, and the full bundled font and scanner-model
licenses, available offline.

- Card information and unmodified images are retrieved from [Scryfall](https://scryfall.com/docs/api).
- Optional reference prices use the [public Cardmarket price guide](https://insight.cardmarket.com/en/Articles/scryfall-x-cardmarket) for EUR and the [Scryfall bulk card export](https://scryfall.com/docs/api/bulk-data) for USD.
- The desktop interface uses the unmodified Alegreya Regular and Bold fonts by
  Juan Pablo del Peral for Huerta Tipográfica, from [Alegreya v2.008](https://github.com/huertatipografica/Alegreya/tree/v2.008).
  The fonts are licensed under the [SIL Open Font License 1.1](assets/fonts/alegreya/OFL.txt).
  Include that notice with any distributed desktop binary.
- The bundled English and German OCR models come from
  [tessdata_fast](https://github.com/tesseract-ocr/tessdata_fast/tree/87416418657359cb625c412a48b6e1d6d41c29bd).
  They carry their own Apache 2.0 license, included with the models.
- Collection databases, card images, photos, and downloaded price guides do
  not belong in this repository. A code license or public distribution
  decision does not apply to third-party assets.
