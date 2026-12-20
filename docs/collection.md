# Collection guide

[Back to the README](../README.md) · [Android guide](android.md) · [Connect an agent](mcp.md)

Start with [your first card](../README.md#add-your-first-card). After that,
use **Collection → Add cards** to look up another card by name. Choose
**Change printing** to pick another edition or language. Use the **Foil**
switch for printings available in nonfoil and foil. If Etched is available,
choose a finish from the list.

- [Find a card](#find-the-copies-you-own) or [record its location](#track-where-a-card-is-stored)
- [Review or undo an addition](#review-or-undo-a-recent-addition)
- [Check set completion](#check-set-completion) or [work with decks](#work-with-decks-and-card-details)
- [Back up the collection](#back-up-or-restore-your-collection) or [transfer inventory as CSV](#transfer-your-inventory-as-csv)
- [Turn on prices](#how-price-estimates-work)

## Add a stack from one set

1. Open **Sets** and search by name or code. If the set isn't there,
   add one card from it in **Collection**. Sleeveleaf downloads the set's
   card list in the background and saves it for offline use.
2. Open the album. Once the list is ready, click **Add cards**, choose
   the language and finish, and enter collector numbers or printed titles.
   You can use a custom language label if the catalog lacks that language.
3. Review the entries and click **Save batch**.

Only cards you add appear in the album. You can also
[scan the stack with Android](android.md#scan-a-stack-from-one-set).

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
Open a batch to see the cards, languages, finishes, and quantities you
added. The badges break down the original counts by type, rarity, color,
language, and foil status. Hover over a badge for its label.

Activity estimates the value of the batch and of each entry. For multiple
copies it also shows the unit price. Estimates use the latest saved prices
for the selected market and the original quantities, even if you later
removed some copies.
If prices are missing, the batch total shows how many copies it covers.
History starts when you upgrade to a version with Activity.

Open the latest active batch and choose **Preview undo** to see how many
copies will remain. **Undo this batch** removes the added copies and any
deck links that batch created. If another batch has been added or one of the
affected entries has since had its quantity or deck links edited, Sleeveleaf
leaves the entire batch in place. Undone batches remain visible in Activity.

## Find the copies you own

Press **Ctrl+K** on Windows or Linux, or **⌘K** on macOS, to search
owned cards, sets, decks, and app sections offline. Try a name or a set
code followed by a collector number. Quick search tolerates minor typos.
Use the arrow keys to select a result, **Enter** to open it, or **Esc**
to close the search.

### Filter the gallery

Search by collector number, English name, or a saved printed name.
In **Collection** you can also search by storage location. Open **Any set**
to pick a set or **No set recorded**. The language filter uses the language
of your copies, including custom labels.

Click the Sleeveleaf logo to return to the top of **Collection** with
the search and filters cleared. Your sort order stays the same.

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

### Filter by card properties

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

### Filter by universe

Open **All universes** in the collection or a deck to show **Magic worlds
only**, **All crossovers**, or a known franchise represented in that view.
The set menu then shows only sets with matching owned printings in that
view. If your selected set no longer matches, the set menu returns to
**Any set** without clearing your other filters.

A card's universe follows its printing. An Ikoria card and its Godzilla
variant can appear in different groups.

The filter works offline with built-in rules for known sets and selected
printings in mixed sets. **Unknown universe** covers cards without enough
information and sets or printings not covered by those rules. They stay out
of **Magic worlds only**. **All crossovers** includes Universes Beyond and
other licensed crossovers such as Dungeons & Dragons.

The same menu is available in **Sets** and works alongside the name or code
search and sort order. A set appears if at least one of your printings in it
matches. A mixed set can appear under multiple universes, but its album,
completion and saved value still reflect the whole set and your copies in it.

### Sort and browse cards

The collection, set albums, and decks show more cards as you scroll. The **Sets**
list works the same way. Turn off **Infinite scroll** in **Settings → Appearance**
to use **Load more** instead.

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

### Read the summary

The summary always covers the whole collection, set, or deck, even when
you filter the gallery. Each set and collector number counts as one unique
card across languages and finishes. The other totals count copies.

Click the foil count to show Foil and Etched copies. Click again to clear
that filter. You can combine it with type, rarity, color, and language
badges. Hover for a label. Active filters are highlighted. Badges for
unknown values only show counts. Clicking a badge in the deck list opens
the deck with that filter applied.

- A card with several types counts toward each type.
- Tokens count under Tokens in the rarity breakdown and keep their types.
- Multicolor cards count only under Multicolor, though clicking a single
  color also finds multicolor cards of that color. Unknown color and
  colorless are separate.

## Check set completion

Open **Sets** to see how many different collector numbers you own in each
set. Three copies of the same number count once. When the full set size
is available, the list and the album show the same percentage. Sleeveleaf
can fetch the set size in the background without adding cards.

Sort by name, set release year, completion, or saved total value. Unknown
values come last. Value sorting uses the estimate shown for your copies,
including partial estimates, without fetching new prices.

## Work with decks and card details

In **Decks**, enter a name and click **Create deck**. To link a card
you already own, open it and choose **⋯ → Add to deck…**. You can also
choose a deck when adding new cards.

A deck includes all your copies of the selected printing, language, and
finish. The same copies can appear in several decks. **Remove from deck**
and **Delete deck** leave the cards in your collection. Removing the last
copy from your collection removes its links from every deck.

### Browse card details

In card details, click the **←** and **→** buttons or use the corresponding
arrow keys. They follow the current collection, set album, or deck in its
filtered, sorted order, including cards farther down the gallery. Each owned
language and finish pair is a separate step. Navigation stops at the first and last cards.

Click the set name in card details to open its album. The copy counts and
quantity controls are below the artwork.

Click the artwork to enlarge it. Press **Esc** or click outside the image
to return.

### Add a note or change a faction

In a card’s **⋯** menu, use **Add note** or **Edit note** to keep a plain-text
note for that set, collector number, and finish. Notes appear below the count.
They stay on the desktop and aren’t shared with Android or MCP. **Custom
faction** changes the catalog faction for all languages and finishes of that
collector number. Clear either field and save to remove the note or restore
the catalog faction.

### Artists, rules, and related cards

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
to resize text without resizing the card art. You can also set text size
and interface language here. English, Deutsch, and Русский apply immediately.
[Android preferences](android.md#customize-the-phone-app) are saved separately.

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

**Import adds copies.** Importing the same file twice adds those copies
twice. To move your entire collection to another computer, use a
[backup](#back-up-or-restore-your-collection) instead.

In **Settings → Collection data**, choose **Export CSV…** or **Import CSV…**.
The file uses UTF-8 and commas. Export includes every printing, language,
finish, and quantity, regardless of gallery filters. It leaves out storage
locations, decks, notes, faction labels, prices, dates, Activity, art, and
cached card details.

Use an export as a template. Required columns are `name`, `language`, `finish`,
and `quantity`. Optional columns are `set`, `set_name`, `collector_number`, and
`scryfall_id`. Columns can appear in any order. Keep unknown fields blank.
A Scryfall ID or set name requires a set code. Use `nonfoil`, `foil`, or
`etched` for the finish, a positive whole number for quantity, and a language
code or custom label. Here is a row for two German foils.

```csv
name,set,collector_number,language,finish,quantity
"Lantern, Example",demo,47a,de,foil,2
```

Import works offline and shows totals before saving. It reuses an exact
cached printing by ID, or an unambiguous cached match when the ID is omitted.
When the printing is not cached, the copy is saved as a manual entry with the
provided fields. Review the totals and choose **Add copies** to save.
If a row cannot be saved, none of the file is applied.
The desktop file limit is 32 MiB.

## How price estimates work

In **Settings → Prices**, choose **Cardmarket Trend (EUR)** or **Scryfall
estimate (USD)** and turn on **Sync prices**. Sync starts off, with
Cardmarket selected.

**Collection**, set albums, and decks show the total value of your copies
before filters. A partial estimate tells you how many copies have a price.
Open a card to check the unit price, source, and date for its finish.

- **Cardmarket** covers nonfoil and foil when quoted.
- **Scryfall** can also cover Etched. Its USD estimates come from the public
  Default Cards export. They match exact paper printing IDs, so some
  localized printings may have no quote.

Sleeveleaf skips missing quotes. It never converts currencies or fills gaps
from the other market. Neither source accounts for a specific seller or the
condition of your copy.

### Update prices

While open with sync enabled, Sleeveleaf checks the selected source
automatically at most once every 24 hours. It saves the latest successful
download for each market, including prices for cards you don't own yet.
Switching markets shows that market's saved prices immediately. Turning
off sync stops new checks and keeps saved prices.

For an earlier check, open a card and choose **⋯ → Refresh price** with
sync enabled. For Cardmarket this can also fill in a missing product ID.
Sleeveleaf spaces out repeated checks, respects server retry delays, and
avoids downloading unchanged exports when possible. A failed update keeps
the previous prices. Refreshing prices leaves your cards unchanged.
