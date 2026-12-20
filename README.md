# Sleeveleaf

Sleeveleaf is a free app for managing your paper Magic: The Gathering
collection on **desktop and Android**. Your collection lives on your
computer. No account or cloud service is required.

Already have that foil? [Check on your phone](#edit-your-collection-on-android),
even offline. You can browse your decks, find a card by binder, or add a
copy at the shop. Sync over your local network when you get home. For a
stack from one set, [use the Android scanner](#scan-cards-with-android).

![Sleeveleaf on desktop and Android showing the foil filter, sets, decks, quick search, full-screen card zoom, offline copy changes, sync review and theme settings](docs/media/sleeveleaf-demo.gif)

*The demo uses fictional cards and original sample art.*

## Install Sleeveleaf

If there's a build for your computer on [GitHub Releases](https://github.com/olegbespalov/sleeveleaf/releases),
here's how to open it.

- **Linux (x86-64)** — Download the AppImage, mark it as executable in your
  file manager, then open it.
- **macOS** — Download the ZIP for your Mac (Apple Silicon or Intel) and unzip
  it. The app isn't notarized, so macOS may block it.

Otherwise, follow the [build guide](docs/development.md#desktop-setup) to
build from source on Linux, macOS, or Windows.

For **Android**, download the file ending in `-android.apk` from
[GitHub Releases](https://github.com/olegbespalov/sleeveleaf/releases),
open it on your phone and [pair it with your computer](#edit-your-collection-on-android).
Install later releases over the existing app to keep your data. If a release
has no APK, you can [build from source](docs/development.md#android-setup).

If you're switching from a local debug build, sync pending edits and send
any scanner drafts first. Android requires you to uninstall the debug build
because it uses a different signing key. Uninstalling clears local data, so
you'll need to pair again.

## Add your first card

1. Open **Collection** and search for the card by name. You don't need to load
   its set first.
2. Compare the preview and release year when available. Pick the version
   that matches the set, collector number, and language on your card.
3. Choose the finish and quantity, then click **Add to collection**.

Can't find the right version, or don't have internet? Choose **Add manually**
and leave the set code or collector number blank if you don't know it.

## Once you have a few cards

Use **Collection** to find what you own across all sets. In **Sets**, see
how much of each set you own or [enter a stack from one set](docs/collection.md#add-a-stack-from-one-set)
by collector number. Use **Decks** to group cards you already own. Removing
a card from a deck doesn't remove it from your collection.

Open **Activity** to see how many copies each batch added by type, rarity,
color, and language, including a separate foil count. You can preview undoing the latest
one. [See how undo handles later edits](docs/collection.md#review-or-undo-a-recent-addition).

Click the Sleeveleaf logo to return to the top of your collection without
search or filters. Your sort order stays the same. Click the foil total to
show only Foil and Etched copies, without clearing your other filters. Click
it again to turn the filter off.

Press **⌘K** on macOS or **Ctrl+K** on Windows and Linux anywhere in the
desktop app to find an owned card version, set, deck, or section. Search works
offline and tolerates minor typos. For a specific card, try its set code
followed by its collector number. Use the arrow keys to select a result,
**Enter** to open it, or **Esc** to close. Card results show thumbnails when
the artwork is already cached.

In card details, use **←** and **→** to browse the cards in the same order as
the gallery you came from. Different languages and finishes have separate
tiles and details. On cards with more than one face, each face gets
its own mana cost, type line, and rules when known. You'll also see other
languages, finishes, and printings you own, plus any linked cards in your
collection. Click the artwork to enlarge it and press **Esc** to return.

Go to **Settings → Appearance** to change the language, text size, or theme.
See the [collection guide](docs/collection.md) for filters, notes,
[local backup and restore](docs/collection.md#back-up-or-restore-your-collection),
[CSV import and export](docs/collection.md#transfer-your-inventory-as-csv),
and [optional prices](docs/collection.md#how-price-estimates-work).

## Edit your collection on Android

Connect your phone and computer to the same private network for the first
sync. After that, you can leave your computer at home.

1. On the computer, open **Settings → Android collection sharing**. Select
   the private address, enable sharing and choose **Pair a phone**.
2. On first launch, tap **Scan collection QR code** or **Enter pairing details**.
   If you skipped setup, tap **Connect to computer** in Collection.
3. Approve the phone on the computer. In Collection, tap **Download collection**.
   Keep the desktop open with sharing enabled during the download.

The bottom bar switches between **Collection**, **Sets**, **Decks** and
**Scanner**. Open the **⋮** menu for **Activity** and **Settings**.
The sync icon opens a review screen. Opening it does not send any edits.

### Customize the phone app

Open **⋮ → Settings**, or tap the gear during setup or in Sync.
Choose **System**, **Light** or **Dark** and select English, Deutsch or Русский.
Adjust text from 80% to 140% of your Android text size. These preferences
stay on your phone. Changing the interface language leaves card languages
unchanged.

Open **Settings → About** to check the installed version, visit the project
on GitHub or read the app and scanner model licenses offline.

### Away from the computer

Search **Collection** by name, collector number or storage location. Images
download separately from the desktop cache. The text is available immediately,
even when a preview is missing. A label marks images in another language.

Tap the foil count to show Foil and Etched copies. Open **Summary** and tap
a type, rarity, color or language to narrow the results. **Filters** also
lets you choose a universe, set, faction, release year or artist. Tap a
selected filter to remove it. The totals always cover the whole collection
or album. Tap the sort icon beside the current order to change it.

Open **Sets** to find a set by name or code, choose a universe, or sort by
year or completion. Open an album to see every variant you own in collector
number order. Three versions of number 7a count once toward completion.
If the desktop doesn't know the set size yet, you'll see only the owned
count. Sync once with an updated desktop to get the new filters and set years.

Tap the magnifying glass for **Quick search** across cards, sets, decks
and sections. Back from a card returns to your results. Press Back again
to return to the gallery with your filters intact. Try a name with a
typo or a set code and number such as `GRD 7a`. In **Filters → Card properties**,
combine an English rules phrase with a keyword, subtype or range. A subtype
and combat stats must match the same face. Choose **Variable** for printed
values such as `1+*`.

The number beside the picture counts copies of that language and finish.
Below it are the same rarity and type icons you see in **Summary**. A rainbow
border marks Foil, and a separate icon marks Etched.

The gallery shows each half of a split card on its own line with its mana
cost. Open the card to read each half's type and English rules together.
Both halves share the same artwork and copy count. Artist credits appear
below the card.
Tap the picture in a gallery or in card details to see the whole card
full screen. Pinch or double-tap to zoom, then drag to pan. Tap **×** or
press Back to close. Tap the name in the gallery to open card details.

Sync with an updated desktop to get sharper images. The phone downloads
gallery previews first, then larger copies when available and space permits.
The viewer works offline and falls back to the small preview if necessary.

In card details, swipe left or right to follow the current
gallery order. Links to other versions and related cards cover everything
you own, even when filters hide those cards.

**Decks** shows the decks you made on the desktop. Changing a linked
quantity updates every deck that uses it. **Activity** shows the original
counts for each addition, including batches later undone. Manage deck
membership and undo additions on the desktop.

If the desktop has saved prices, sync to see its selected market, quote date
and price per copy. Choose **Cardmarket Trend (EUR)** or **Scryfall estimate (USD)**
in **Settings → Prices** on the computer. Totals cover the whole collection,
set or deck. Partial estimates show how many copies have prices.
Changing the market takes effect on the phone after the next sync.

Open a card and tap **+** or **−** to change the number of copies on the
phone immediately. Tap the number to enter an exact quantity and choose
**Save**. Removing the last copy asks for confirmation. When several positions
share a tile, choose the one you want. Removing a variant removes its links
from every deck. Other languages and finishes stay in the collection.
To add a new card, tap the round **+** at the bottom right of **Collection**.
Enter the actual card language and finish. Leave the set code or collector
number blank if unknown.

### Back on your network

Tap the sync icon to review changes or cancel an unsent edit. **Sync now** sends
edits and downloads desktop changes. If the desktop only supports downloads,
the phone keeps your edits until you update Sleeveleaf on the computer and
sync again. If a previous addition is awaiting confirmation, downloads
pause too, so the phone won't count the same card twice. You can still
cancel unsent changes. If a transfer stops, retry. An edit
made during transfer may need another sync. If both devices changed one
position, compare the original, phone and desktop counts. Keep the desktop
value or confirm the phone value, then sync again. Check the new count
before confirming a removal. A missing position cannot be recreated from a
quantity edit. After a desktop restore, sync to get the new collection and
review queued edits before sending them.

If the desktop address changes, enable sharing on the new address. Android
tries the last address first, then looks on the local network. If discovery
is blocked, use **Enter desktop address** in Sync. Copy the IPv4 address
and port shown on the desktop. Allow local network access in Android
settings if prompted. An address change alone needs no new QR code.
If the desktop key changed, verify the computer before pairing again.

### Clear local data or reconnect

Open **Settings → Connection and offline data**.

- **Image cache** shows how much space previews use. Tap
  **Clear cached images** to free space. Your cards
  and pending changes stay on the phone. The next sync can download
  missing images again.
- **Remove offline collection** removes the downloaded cards and images
  from this phone. Finish or cancel pending changes first. Pairing stays
  in place so you can sync again.
- **Clear saved connection** forgets this phone’s pairing. Local cards and
  edits stay on the phone. For a lost phone, use **Revoke access** on the
  desktop. This blocks future syncs and cannot erase the offline copy.
  Pair again with the original collection to send pending changes.

These controls leave the scanner draft intact. Clearing all app storage in
Android settings also deletes unsent work and the scanner draft.

## Scan cards with Android

The **Scanner** tab uses the same phone pairing as **Sync**. If you've
already paired your phone, you can start with the set. Otherwise,
[pair it once](#edit-your-collection-on-android). Update both apps if
your scanner still asks for a second QR code.

1. On the computer, open the album in **Sets**. Once its card list has
   downloaded, choose **Receive from Android → Start receiving**.
2. On the same local network, open **Scanner → Load set** on the phone.
   Check the set name, then tap **Scan card**. You can scan offline
   once the set is on the phone.
3. Check the card, language and finish. Tap **Add to draft**.
   When your stack is ready, tap **Send draft**.
   The computer receives for up to ten minutes or until you close the
   receiving screen. If needed, start receiving again for the same set
   and retry. The phone keeps the batch until the computer confirms it.
   Retrying won't add the copies twice.

If a printing or finish is missing after **Refresh set**, use **Edit**
on the flagged row to choose a replacement. A batch that is still waiting
for confirmation retries with its original entries.

When you select a card, the scanner shows your offline copies of that exact
set and collector number by language, finish and storage location. Counts
include pending collection edits and exclude the scanner draft.

Card photos stay in memory on the phone. Starting the receiver shares
only the card list for that set with paired phones. To see the new copies
in the Android collection, enable collection sharing and tap **Sync now**.

## Connect your agent

Once connected, you can ask things like “Which German foils do I own?” or
“Add these card photos to my collection.” Your agent reads the markings on
the cards, and Sleeveleaf matches and saves them together, even across sets.
Ask for a preview if you want to check the matches before saving. For cards
you have filed, [organize them from binder photos](docs/mcp.md#organize-binder-pages-from-photos).

Add Sleeveleaf to the MCP settings of the agent you already use. A local
runner can launch Sleeveleaf with `--mcp` and needs no token. If your runner
expects a URL, Sleeveleaf can provide one and generate the token.
[See the config, Python example, and Codex setup](docs/mcp.md).

## License

The original desktop and Android code is licensed under
[GPL-3.0-only](LICENSE). If you distribute a modified build, you must make its
corresponding source available to recipients under the same license. The code
license doesn't cover card art, card data, Oracle text, or trademarks.

## Sources and notices

Card data, images, and English Oracle text come from [Scryfall](https://scryfall.com/docs/api).
Optional prices come from [Cardmarket](https://insight.cardmarket.com/en/Articles/scryfall-x-cardmarket)
(EUR) or [Scryfall](https://scryfall.com/docs/api/bulk-data) (USD).

The desktop uses [Alegreya Regular and Bold](https://github.com/huertatipografica/Alegreya/tree/v2.008)
by Juan Pablo del Peral for Huerta Tipográfica under the
[SIL Open Font License 1.1](assets/fonts/alegreya/OFL.txt). Include its notice
with any distributed desktop binary. The Android scanner uses English and
German [tessdata_fast models](https://github.com/tesseract-ocr/tessdata_fast/tree/87416418657359cb625c412a48b6e1d6d41c29bd)
under Apache 2.0. The GitHub icon comes from [Octicons](https://github.com/primer/octicons/blob/main/icons/mark-github-16.svg)
under the [MIT License](assets/octicons/LICENSE). Bundled licenses are available
offline in **About**.

Sleeveleaf is unofficial Fan Content permitted under the
[Fan Content Policy](https://company.wizards.com/en/legal/fancontentpolicy).
Not approved or endorsed by Wizards. Portions of the materials used are
property of Wizards of the Coast. © Wizards of the Coast LLC.
