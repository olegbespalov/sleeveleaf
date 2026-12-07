# Sleeveleaf

<img src="assets/brand/sleeveleaf.svg" alt="Sleeveleaf logo" width="80" height="80">

Sleeveleaf is a free desktop app for collecting paper Magic: The Gathering
cards. Add a card by name, keep cards from every set in one album, and see what
you own in each language and finish.

Your collection lives on your computer. There’s no account or cloud sync. You
can scan cards with the optional Android companion, but you don’t need a phone
to use Sleeveleaf.

![Sleeveleaf desktop demo cycling through the collection, card details, set progress, and a deck](docs/media/sleeveleaf-demo.gif)

*Recorded in Sleeveleaf with fictional cards and original sample artwork.*

## Get started

When a build is available on [GitHub Releases](https://github.com/olegbespalov/sleeveleaf/releases),
mark the Linux x86-64 AppImage as executable and open it. On macOS, download
the ZIP for Apple Silicon or Intel and extract `Sleeveleaf.app`. The macOS
builds are not signed with Developer ID or notarized.

You can also build and open Sleeveleaf from this repository:

```sh
cargo run --locked
```

See the [build guide](docs/development.md#desktop-setup) for Linux, Windows, and
macOS requirements.

1. On the first screen, search for a card you own. No need to load a set first.
2. Pick the printing that matches your card’s set, collector number, and language.
3. Choose the finish and quantity, then select **Add to collection**.

New printing lookups need an internet connection. If you’re offline or can’t
find your printing, use **Add manually**. Enter what you know and leave the
set code and collector number blank if you’re unsure.

## Make the collection yours

- **Collection** shows everything you own, with recent additions first.
  Combine search with filters for set, language, color, and more. Each finish
  has its own entry, so you can see your foil and nonfoil copies separately.
- **Sets** shows your progress one set at a time. Albums only show cards you
  own. For a stack from the same set, load the set by code once, then use
  **Add cards** in its album to enter the batch, even offline.
- In **Decks**, group cards you already own. A card can belong to more than one
  deck, and removing it from a deck doesn’t remove it from your collection.
- Open a card to see its artist, release year, and English Oracle rules text
  when available. You can also leave a private note.

In **Settings → Appearance**, choose English, Deutsch, or Русский, adjust the
text size, or select a theme. The sun or moon beside **About** switches between
light and dark. These settings don’t change your cards or their languages.

## Scan cards with Android

Use the Android companion when you have a stack from one set. It uses the
camera to read collector numbers, with English and German titles as a second
clue. You review the results before anything reaches your collection.

1. On the desktop, load the set, open **Receive from Android**, and select
   **Start receiving**.
2. On Android, scan the pairing QR code while both devices are on the same
   local network.
3. Scan and review your cards. Correct the language or finish if needed,
   then send the batch. If the connection drops, retry without adding copies
   twice. Your draft stays on Android until the desktop confirms it.

The phone gets a small reference list for the current set, not your inventory.
Card photos are held in memory during recognition and review, not saved.
See [how to build the Android app](docs/development.md#android-setup).

## Bring your inventory, check prices, or connect an agent

- **CSV transfer** in **Settings → Collection data** exports all your owned
  copies. Import works offline, shows totals before saving, and adds copies
  without replacing what you already own. It’s an inventory file, not a full
  backup. [CSV format and examples](docs/collection.md#transfer-your-inventory-as-csv)
- **Price estimates** are optional. In **Settings → Prices**, choose
  Cardmarket Trend (EUR) or Scryfall estimate (USD) and turn on **Sync prices**.
  Sleeveleaf shows what the priced copies add up to and tells you when some
  copies have no quote.
  [How price estimates work](docs/collection.md#how-price-estimates-work)
- **Agent access (MCP)** lets a trusted local client search your collection,
  add cards, and manage decks. Enable HTTP in **Settings → Agent access (MCP)**
  while the app is open, or run the built executable with `--mcp` for stdio.
  [Connect a client and explore the tools](docs/mcp.md)

## More about Sleeveleaf

- [Collection guide](docs/collection.md) for batch entry, filters, notes,
  and what’s available offline.
- [Build and test guide](docs/development.md) for development and Linux
  integration, including `sleeveleaf://` links.

## License

The original Sleeveleaf desktop and Android source code is licensed under the
[GNU General Public License, version 3 only](LICENSE) (`GPL-3.0-only`).
If you distribute a modified build, you must make its corresponding source
available to recipients under the same license.

The code license does not grant rights to Magic: The Gathering card data,
artwork, Oracle text, or trademarks. Bundled third-party assets retain their
own licenses, listed below.

## Sources and notices

Card data, images, and English Oracle text come from [Scryfall](https://scryfall.com/docs/api).
Optional estimates use the [Cardmarket price guide](https://insight.cardmarket.com/en/Articles/scryfall-x-cardmarket)
for EUR or the [Scryfall bulk export](https://scryfall.com/docs/api/bulk-data) for USD.

The desktop app uses [Alegreya Regular and Bold](https://github.com/huertatipografica/Alegreya/tree/v2.008)
by Juan Pablo del Peral for Huerta Tipográfica, under the
[SIL Open Font License 1.1](assets/fonts/alegreya/OFL.txt). The Android scanner
uses English and German [tessdata_fast models](https://github.com/tesseract-ocr/tessdata_fast/tree/87416418657359cb625c412a48b6e1d6d41c29bd)
under Apache 2.0. Open **About** to read the bundled licenses offline.
Include the Alegreya notice with any distributed desktop binary.

Sleeveleaf is unofficial Fan Content permitted under the
[Fan Content Policy](https://company.wizards.com/en/legal/fancontentpolicy).
Not approved or endorsed by Wizards. Portions of the materials used are
property of Wizards of the Coast. © Wizards of the Coast LLC.
