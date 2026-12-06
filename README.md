# Sleeveleaf

A quiet, local album for one Magic set. Sleeveleaf keeps your paper collection on
your computer and uses Android as a camera and outbox, not as a second catalog.
There are no accounts, cloud sync, or background services.

## Desktop

Build and open the native Iced application with:

    cargo run --locked

Use a recent stable Rust toolchain and a working C toolchain for bundled SQLite.
On Windows use an MSVC Rust toolchain. On macOS install Xcode Command Line Tools.
On Linux a working Wayland or X11 desktop is required. The album follows the
system light or dark theme.

1. Enter a set code (for example, **DSK**). The initial load needs Internet
   access and can take several seconds for sets with many localizations.
2. Browse **Owned**, **All**, or **Missing**. Set progress counts distinct
   collector numbers, not language copies or finishes. The summary beside
   progress counts owned copies by type and rarity regardless of filters.
   Hover over a summary icon to see its category.
   A multi-type card counts toward each of its types.
   Combine rarity, type, color and faction with search. A card matches the types on either face.
   Single-color choices include multicolor cards of that color, and use card
   colors rather than Commander color identity. Set progress remains unchanged.
   If a set was saved before filters were added, use **Refresh card details**
   once while online. This updates metadata without replacing the collection.
3. In **Add cards**, choose the language and finish once, then enter a printed
   title or collector number. Review the rows and choose **Save batch**.
   Manually selected languages keep the chosen reference printing and are
   stored on the owned copy.
4. Supported Scryfall emblems identify factions such as Ravnica guilds and
   Tarkir clans. A missing emblem does not imply a faction. In card details,
   save a custom faction to override it for that collector number in every
   language. Clear the custom label and save to restore the catalog value.

Card details include English **Oracle text** from Scryfall, separate from the
language of the owned printing. It is cached on the desktop with the loaded
set for offline reading. Use **Refresh card details** in Settings to fill an
older catalog or update the cached wording. Oracle text is not part of the
Android sync index and must not be included in the repository or builds.

The database and image cache follow per-user system directories. After a set
is loaded, the collection remains editable offline. Card images already cached
can be viewed without a connection.

### Work with agents over MCP

Load a set in the desktop app first, then build with `cargo build --locked`.
In your MCP client, register the absolute path to the `sleeveleaf` executable
(`target/debug/sleeveleaf`, or `target/debug/sleeveleaf.exe` on Windows) as a
[stdio server](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports#stdio)
with the single argument `--mcp`. The client launches it on
demand under the same user account as the desktop app. It uses the same local
database, works offline and needs no running window or network listener. An
already open desktop window picks up newly added copies automatically.

- **`search_cards`** returns one row per collector number, available printings,
  their languages and finishes, and the matching owned copies. With no
  arguments it lists the set. Combine `query` (collector number, English name,
  or printed name), `scope` (`all`, `owned`, `missing`), `rarity`,
  `card_type`, `color`, and `faction` (exact name, case-insensitive) or
  `no_faction`. Use `next_offset` as `offset` to fetch the next page. The
  default page size is 20 and the maximum is 100. Results omit art, prices,
  and Oracle text.
  For example, `{"scope":"missing","color":"blue","card_type":"instant_or_sorcery"}`
  lists missing blue instants or sorceries.
- **`add_cards`** writes a batch to the collection. Pass the `set` and
  `printing_id` values from search, a new UUID as `batch_id`, and an
  `entries` array with `printing_id`, `language`, `finish`, and `quantity`
  for each row. Use the actual language of the owned copy, even if it is not
  in the catalog. Only finishes offered by the printing are accepted. If
  retrying, send the same batch ID and entries to avoid adding copies twice.

Only register the server in a client you trust to read and add to your
collection. The tools do not remove copies or change settings.

### Optional prices

Settings → **Sync Cardmarket prices** is off by default. When on, the open
application attempts one update per 24 hours. Sleeveleaf uses the public
Cardmarket Magic price guide and stores the source date, product ID, finish
and euro cents locally. A missing quote is not zero. Trend is a reference for
the printing and finish, not a quotation for a particular language, condition
or seller. Disabling sync keeps prior quotes and stops future requests.

## Android companion

Build from the Android directory using the checked-in Gradle Wrapper, JDK 21,
Android SDK Platform 36 and Build Tools 36.0.0:

    cd android
    ./gradlew ktlintCheck lintDebug assembleDebug testDebugUnitTest

1. On the computer, open **Receive from Android**, select the private LAN
   address if the computer has more than one, and start receiving.
2. On Android, scan the pairing QR. This copies a small index for the current
   set, without card art or prices. It does not expose the desktop inventory.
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

The default application language is English. Desktop strings live in
`locales/en.ftl` and support per-message fallback to English. Android
uses default Compose string and plural resources under `android/app/src/main/res/values`.
The language of a card is independent of the UI language and remains unchanged
when a translation is added. Never localize data keys or network fields.

## Verification

    cargo fmt --check
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked --all-targets

Run the Android checks from `android/` using the Gradle wrapper:

    ./gradlew ktlintCheck lintDebug assembleDebug testDebugUnitTest

Use `cargo fmt` and `./gradlew ktlintFormat` to fix formatting. The same checks
run in CI and fail on warnings from Clippy, the Kotlin compiler, and Android
Lint. Android dependency-update and app-icon suggestions remain informational.
Clippy adds rules for panic-prone code, potentially lossy casts, and discarded
futures without enabling blanket `pedantic` rules. Tests can use direct fixture
access and fail-fast assertions. Keep any necessary lint suppression local and
state why it is safe. Do not mask the existing code with a lint baseline.

The optional public-source smoke test requests the Scryfall catalog and the
official Cardmarket export:

    cargo test public_sources_smoke -- --ignored --nocapture

On a running Android emulator, run the on-device OCR and localization smoke
tests with `cd android && ./gradlew connectedDebugAndroidTest`. The external
reference-image and paired-desktop tests run only when their fixtures are
provided.

The CI configuration builds and tests Linux, Windows, macOS Apple Silicon,
macOS Intel and Android without creating releases. A successful build alone
does not replace checking the window on each desktop or testing a real camera.

## Sources and notices

Sleeveleaf is unofficial Fan Content permitted under the Fan Content Policy.
Not approved or endorsed by Wizards. Portions of the materials used are
property of Wizards of the Coast. © Wizards of the Coast LLC.

- Card information and unmodified images are retrieved from [Scryfall](https://scryfall.com/docs/api).
- Optional reference prices use the [public Cardmarket price guide](https://insight.cardmarket.com/en/Articles/scryfall-x-cardmarket).
- The bundled English and German OCR models come from
  [tessdata_fast](https://github.com/tesseract-ocr/tessdata_fast/tree/87416418657359cb625c412a48b6e1d6d41c29bd).
  They carry their own Apache 2.0 license, included with the models.
- Collection databases, card images, photos, and downloaded price guides do
  not belong in this repository. A code license or public distribution
  decision does not apply to third-party assets.
