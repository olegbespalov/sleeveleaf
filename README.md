# Sleeveleaf

Sleeveleaf is a free app for managing your paper Magic: The Gathering
collection on **desktop and Android**. Add your cards, then sort, filter,
and group them into decks. Your collection lives on your computer.
You don't need an account or a cloud service.

[Install Sleeveleaf](#install-sleeveleaf) · [Add your first card](#add-your-first-card) · [Use Android](docs/android.md) · [Connect an agent](docs/mcp.md)

![Browsing cards and decks on desktop and Android, zooming in on a card, and reviewing offline edits before syncing](docs/media/sleeveleaf-demo.gif)

## Install Sleeveleaf

Start on your computer. Open [GitHub Releases](https://github.com/olegbespalov/sleeveleaf/releases)
and look under **Assets** for your system.

- **Linux (x86-64)** — Download the `.AppImage`, mark it as executable in your
  file manager, and open it. If FUSE is missing, use the
  [terminal workaround](docs/development.md#linux-integration).
- **macOS** — Choose the ZIP with `aarch64` for Apple Silicon or `x86_64` for
  Intel. Unzip it and open `Sleeveleaf.app`. macOS may block the app because
  it isn't notarized.
- **Windows (x64)** — Download the ZIP ending in `-x86_64-pc-windows-msvc.zip`,
  extract it and open `sleeveleaf.exe`. The app is unsigned, so Windows may
  show a warning. If the release has no Windows ZIP, you can
  [build from source](docs/development.md#desktop-setup).

For **Android**, download the file ending in `-android.apk` from the same
release. Open it on your phone and [pair it with your computer](docs/android.md#pair-your-phone).
If you're switching from a debug build, [save your pending changes first](docs/android.md#install-or-update).

## Add your first card

1. In **Collection**, enter the card name and click **Search**. Sleeveleaf
   looks up the card on Scryfall. You don't need to load a set first.
2. Pick the version that matches the set, collector number, and language
   on your card. The picture and release year can help tell editions apart.
3. Choose the finish and quantity, then click **Add to collection**.

Offline or can't find your version? Choose **Add manually**. You can leave the
set code and collector number blank. For your next card, click **Add cards**
in **Collection**.

For a stack from one set, [enter collector numbers](docs/collection.md#add-a-stack-from-one-set)
or [scan the cards with Android](#scan-cards-with-android). If you already
have a spreadsheet, [check the CSV format](docs/collection.md#transfer-your-inventory-as-csv)
before importing.

## Once you have a few cards

- **Collection** shows everything you own. Press **Ctrl+K** (**⌘K** on macOS)
  anywhere in the app to [find a card, set, or deck](docs/collection.md#find-the-copies-you-own).
- **Sets** shows [how much of each set you own](docs/collection.md#check-set-completion).
  Each collector number counts once, even if you have several copies.
- In **Decks**, [group cards you own](docs/collection.md#work-with-decks-and-card-details).
  A card can belong to several decks. Deleting a deck leaves your cards
  in the collection.
- **Activity** groups additions by batch. If you entered a batch twice,
  [preview and undo the latest addition](docs/collection.md#review-or-undo-a-recent-addition).

The [collection guide](docs/collection.md) also covers
[storage locations](docs/collection.md#track-where-a-card-is-stored),
[optional prices](docs/collection.md#how-price-estimates-work), and
[backups](docs/collection.md#back-up-or-restore-your-collection).

## Edit your collection on Android

[Pair your phone and download your collection](docs/android.md#pair-your-phone)
over your private network. You can then check a binder location, add a card,
or change a quantity offline. Back home, open **Sync** to review your edits.
Tap **Sync now** to send them and download changes from your computer.

## Scan cards with Android

[Scan a stack from one set](docs/android.md#scan-a-stack-from-one-set) with
your paired phone. Load the set from your computer, scan offline, then tap
**Send draft** to add the cards to your desktop collection. Scanner drafts
stay separate from **Sync**.

## Connect your agent

Ask “Which German foils do I own?” or [organize a binder from photos](docs/mcp.md#organize-binder-pages-from-photos).
An agent can save changes directly, so ask for a preview if you want to
review the matches first.

[Set up MCP](docs/mcp.md) with a local command (`--mcp`, no token) or a
local HTTP URL and a token from Sleeveleaf. See the [tool reference](docs/mcp-reference.md)
for arguments and examples.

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
