# Collection guide

[Back to the README](../README.md)

## Add a stack from one set

If you don't own any cards from the set yet, add one from **Collection**.
In **Sets**, filter your albums by set name or code, then click the set.
Sleeveleaf downloads the set’s card list in the background once you own a card
from it. The list is saved for offline use and does not add any copies. Once
the list is ready, choose **Add cards**, set the language and finish, and enter
collector numbers or printed titles. Review your entries before choosing **Save batch**. You can
use a custom language label if the catalog doesn't have your printing in that
language.

For a single card, search by name from **Collection**. Select **Change
printing** to pick another language or printing. The review screen uses a
**Foil** switch when the printing has both nonfoil and foil, and an explicit
finish choice when Etched is available.

## Track where a card is stored

Enter an optional **Storage location** when adding a card, or open the card
details and choose **Add location** or **Edit location**. You can enter a binder,
page, or box in your own words. To clear a saved location, empty the field and
save. A card's copies share one location for each language and finish.

To find cards in a binder or box, type part of its name in the **Collection**
search field. You can combine that search with your usual filters. If you have
photos of your binder pages, [ask a connected agent to organize them](mcp.md#organize-binder-pages-from-photos).

## Review or undo a recent addition

Open **Activity** to see recent batches with their local time and source,
including desktop entry, CSV imports, Android scans, and MCP additions.
Open a batch to see which printings, languages, and finishes it added, and
how many copies of each. Activity shows the estimated value of each batch
and each position. For multiple copies of a position, it also shows the
price per copy. Estimates use the latest saved prices for the selected source
and count the copies recorded in the batch, including any you later removed.
If prices are missing, the batch total shows how many copies it covers.
History starts when you upgrade to a version with Activity.

Open the latest active batch and choose **Preview undo** to see how many
copies will remain. **Undo this batch** removes the added copies and any
deck links that batch created. If another batch has been added or one of the
affected positions has since had its quantity or deck links edited, Sleeveleaf
leaves the entire batch in place. Undone batches remain visible in Activity.

## Find the copies you own

Choose **Any set** to narrow the collection to one set or to cards with no set
recorded. You can search by collector number, English name, or a saved
printed name, and combine that search with the gallery filters. The language
filter uses the language of your actual copies, including custom labels.

Enter a phrase such as `draw a card` in **English rules text** in the collection,
a set album, or a deck. It works offline and combines with the name search and
other filters. Sleeveleaf checks the saved English Oracle rules on each face,
ignoring case and differences in whitespace. Cards without saved rules text
are skipped while the field is filled in.

In **Collection**, open **Any year** to pick a printing release year from
your collection. Cards without a saved printing year only appear with
**Any year** selected.
The type filter checks both faces, and a single-color filter can include a
multicolor card with that color. It uses card colors, not Commander color
identity. Choose **Tokens** in the rarity filter to find physical tokens.
They’re marked with a **T**.

Open **Card properties** to combine a subtype or keyword with ranges for
mana value, printed power, or printed toughness. The subtype and keyword
menus are searchable and follow the selected card type in the current
collection, album, or deck. With **Land** selected, the menu hides
power and toughness. For other types those fields appear when a matching
face has a saved value. Changing types clears unavailable properties.
Enter either bound or both. Select **Variable** to match a printed
expression such as `*` or `1+*`. For multi-face cards, the selected type,
subtype, power, and toughness must match the same face. Mana value and keywords use
the saved card-level data. These filters work offline and combine with the
rest of the gallery toolbar.

The collection, set albums, and decks show more cards as you scroll. The **Sets**
list works the same way. Turn off **Infinite scroll** in **Settings → Appearance**
to use **Load more** instead.

Open **All universes** in the collection or a deck to show **Magic worlds
only**, **All crossovers**, or a known franchise represented in that view.
The set menu then shows only sets with matching owned printings in that
view. If your selected set no longer matches, the set menu returns to
**Any set** without clearing your other filters.
For example, the Teenage Mutant Ninja Turtles and Star Trek menus each group
their main set with their companion releases. A card’s universe follows its
printing, not its name. For example, an Ikoria card and its Godzilla variant
can appear in different groups.

The filter works offline with built-in rules for known sets and selected
printings in mixed sets. **Unknown universe** covers cards without enough
information and sets or printings not covered by those rules. They stay out
of **Magic worlds only**. **All crossovers** includes Universes Beyond and
other licensed crossovers such as Dungeons & Dragons.

The same menu is available in **Sets** and works alongside the name or code
search and sort order. A set appears if at least one of your printings in it
matches. A mixed set can appear under multiple universes, but its album,
completion and saved value still reflect the whole set and your copies in it.

Each gallery shows a separate tile for every language and finish you own
of a card. The number beside the artwork counts copies of that version.
Sort by name, matching copy count, or saved per-copy price.
In the collection and set albums, **Oldest releases** and **Newest releases**
sort by the printing's release year and show it on the card tile. Cards
without a saved year come last in both directions.
Cards without a quote come last in either price direction. The collection
defaults to newest additions first, including newly added copies of an
existing card. Undated entries come after dated ones. Set albums default to
collector-number order.

Summaries count all cards and copies in the view before filters, including
Etched in the foil total. A unique card is counted once per set and collector
number, regardless of language or finish. The breakdowns use your actual
copies, including their language. Hover over a badge to see what it means.
Click the foil count to show only Foil and Etched copies. Click again to
clear that filter. The foil count, breakdown badges, and languages keep your
other filters in place. A highlighted shortcut is active, and badges for
unknown values are informational. A badge in the deck list
opens that deck with the corresponding filter already selected. The color
shortcuts use the same matching rules as the color menu, so a single color can
also show multicolor cards.
Tokens have their own rarity bucket and still count toward their card types.
Multi-type cards count toward each type. Multicolor cards count only under
Multicolor, and unknown color is separate from colorless.

The set list can sort by name, the set's own release year in either direction,
completion, or saved total value, with unknown values last.
Value sorting uses the estimate shown for the copies
you own, including partial estimates, without fetching new prices.
Completion counts distinct paper collector numbers you own.
Sleeveleaf shows only the owned count until it knows the full set size, then
shows the same percentage in the list and album. It can fetch the missing set
size in the background without adding printings or copies.

## Work with decks and card details

In card details, click the **←** and **→** buttons or use the corresponding
arrow keys. They follow the current collection, set album, or deck in its
filtered, sorted order, including cards farther down the gallery. Each owned
language and finish pair is a separate step. Navigation stops at the first and last cards.

Click the set name in card details to open its album. The copy counts and
quantity controls are below the artwork.

Create a deck before or after adding cards. Choose it on an add screen or use
**Add to deck…** in the card’s **⋯** menu. A deck links to a specific
printing, language, and finish, and shows all the copies you own of that
combination. Decks can overlap. **Remove from deck** and deleting a deck leave
your inventory alone.

In a card’s **⋯** menu, use **Add note** or **Edit note** to keep a plain-text
note for that set, collector number, and finish. Notes appear below the count.
They stay on the desktop and aren’t shared with Android or MCP. **Custom
faction** changes the catalog faction for all languages and finishes of that
collector number. Clear either field and save to remove the note or restore
the catalog faction.

Click an artist’s name to find their work in the current set album or across
the collection. Clear the artist chip to remove that filter. English Oracle
text is separate from the language of your copy. Known rules symbols appear
inline, like on a card. Saved classification and printing traits remain
available through [MCP](mcp-reference.md#printing-metadata).

In details for a multi-face card, each face gets its own name, mana cost,
type line, and Oracle rules when those fields are saved. The faces are
shown together. The artwork, price, and copy controls still belong to
the whole printing.

**Related in your collection** appears when you own another printing of the
same card or a linked card, such as a token or a pair that melds. It looks
across your whole collection, even when you opened the card from a deck or
a filtered gallery. Click a row to open the corresponding owned printing
and finish. Languages and finishes of the same printing don't count as
other printings. Rows show each printing's release year when known. Other
printings are newest first, with up to four shown by default and a button
to reveal the rest. Linked cards are always shown separately. The section
uses cached Scryfall data and works offline once those details are saved.

**Other versions of this printing** shows the languages and finishes you own
for the same set and collector number, with a copy count for each. It looks
across your whole collection, even when a filter or deck hides a version.
Click a row to open the matching language and finish without changing your
gallery filters. Cards without a known collector number aren't matched.

## Change the look or language

In **Settings → Appearance**, choose **System** to follow the desktop theme
detected at startup. Use **Ctrl + Plus** (or **Ctrl + =**) and **Ctrl + Minus**
to resize text without resizing the card art. In the Android scanner, look
for **Interface language** on the main screen. English, Deutsch, and Русский
apply immediately on each device and are saved separately.

## What works offline

You can edit your saved copies, browse cached card images and details, add
cards manually, and enter batches from a fully loaded set. Manual entry
reuses an unambiguous exact printing if it’s already cached. Otherwise it
keeps only the details you entered. Loading the set later doesn’t guess which
printing you own.

Sleeveleaf saves originals as it displays cards. It also keeps smaller local
previews for galleries and search results. Quick search shows thumbnails
only for already cached art and never downloads images itself. If a printing
has no saved image, you can still find and open the card.

When you’re back online, use the refresh icon in card details to update one
printing, or **Settings → Card data** to refresh saved printings in the open
set. Refresh fills gaps and asks before replacing details that changed. It
doesn’t alter your copies or custom factions. Sleeveleaf can also fill some
missing catalog details for owned cards when it starts.

## Back up or restore your collection

Open **Settings → Collection backup → Save backup** to create a
`.sleeveleaf-backup` file. Keep that file somewhere you can access if you
move to another computer or lose the original collection.

The backup includes all owned printings, languages, finishes, and quantities,
including manual entries. It also includes decks and their memberships, card
notes, storage locations, faction overrides, recorded addition dates, Activity, and saved card
details for offline use. App preferences, MCP credentials, cached images, and
price downloads stay on the original device.

On the destination computer, open **Restore backup**, choose the backup file,
and review the counts. **Replace collection** restores the whole backup in one
operation. If restore fails, the current collection stays intact. If you want
to keep a copy of the current collection, save a separate backup before
replacing it. Both operations work offline.

## Transfer your inventory as CSV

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

```csv
name,set,collector_number,language,finish,quantity
"Lantern, Example",demo,47a,de,foil,2
```

Import works offline and shows totals before saving. It reuses an exact
cached printing by ID, or an unambiguous cached match when the ID is omitted.
When the printing is not cached, the copy is saved as a manual entry with the
provided fields. A new import adds quantities to matching positions and
does not replace existing copies. Importing the same file again from Settings
adds those copies again. If a row cannot be saved, none of the file is applied.
The desktop file limit is 32 MiB.

## How price estimates work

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
