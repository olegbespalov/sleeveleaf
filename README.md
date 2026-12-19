# Sleeveleaf

Sleeveleaf is a free desktop app for keeping track of your paper Magic: The
Gathering cards. Keep cards from every set in one collection and see which
copies are foil, what language they're in, and where you keep them.

Add your cards, then slice & dice your collection right on your computer,
with no account or cloud sync.

![Sleeveleaf desktop demo showing the foil filter, quick search, a split card, artwork zoom, set progress, and a deck](docs/media/sleeveleaf-demo.gif)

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

[Build the Android app](docs/development.md#android-setup) and connect both
devices to the same private network. On your computer, open **Settings →
Android collection sharing**, select your address, turn on sharing and choose
**Pair a phone**. On the phone, open **Sync**, scan the collection QR code
and approve the phone on the computer. Tap **Sync now** for the first download.

You can now search by name, number or location offline. Tap a card to
change its quantity or remove a variant. If several positions share the
same tile, each has its own controls. **Add manually** works without a
set code or collector number. Enter the language on the card.

Open **Sync** to review pending changes or cancel an unsent change. Tap
**Sync now** to send edits and get desktop changes. If the connection drops,
retry. If both devices changed a position, compare the counts and choose
which to keep. Confirm removal again if the desktop count changed. Sync
again to send a reviewed change. A restored desktop collection also
requires review. Clearing the pairing leaves local changes on the phone.

## Scan cards with Android

The optional Android app reads collector numbers from cards in one set at a
time. [Build the Android app](docs/development.md#android-setup), install the
APK on your phone, and put both devices on the same local network.

1. On the desktop, open an album from **Sets**. Sleeveleaf downloads its card
   list in the background when online. Once **Receive from Android** appears,
   open it and choose **Start receiving**.
2. On Android, scan the pairing QR code, then scan your cards.
3. Review the matches and fix any wrong language or finish before sending.
   If the connection drops, resend the same batch. The phone keeps it until
   the desktop confirms it, and retrying won't add the copies twice.

Scanner pairing shares only the card list for that set. Card photos aren’t
saved. Scan batches have their own outbox. Tap **Sync now** after sending a
batch to see the new copies in the Android collection.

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
