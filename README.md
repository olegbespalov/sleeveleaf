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
   collector numbers, not language copies or finishes.
3. In **Add cards**, choose the language and finish once, then enter a printed
   title or collector number. Review the rows and choose **Save batch**.
   Manually selected languages keep the chosen reference printing and are
   stored on the owned copy.

The database and image cache follow per-user system directories. After a set
is loaded, the collection remains editable offline. Card images already cached
can be viewed without a connection.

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
    ./gradlew assembleDebug testDebugUnitTest lintDebug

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
