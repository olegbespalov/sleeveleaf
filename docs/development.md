# Build and test Sleeveleaf

[Back to the README](../README.md) · [Project conventions](../AGENTS.md)

## Desktop setup

Use a recent stable Rust toolchain and a working C toolchain for bundled
SQLite. Use an MSVC Rust toolchain on Windows and Xcode Command Line Tools on
macOS. Linux needs a working Wayland or X11 desktop.

Clone the repository and open its directory. If you already have a copy,
run the last command from the directory containing `Cargo.toml`.

```sh
git clone https://github.com/olegbespalov/sleeveleaf.git
cd sleeveleaf
cargo run --locked
```

Sleeveleaf uses per-user system directories for the database and image cache.

Earlier development databases with a single-set catalog are upgraded on first
open by the desktop or stdio MCP. The upgrade keeps the original default set,
prefers newer cached details, and leaves inventory and receipts unchanged.

## Android setup

Use JDK 21, Android SDK Platform 36, and Build Tools 36.0.0. Use the Gradle
wrapper checked into `android/`. Start from the repository root.

```sh
cd android
./gradlew assembleDebug
```

The debug APK is written to `android/app/build/outputs/apk/debug/app-debug.apk`
relative to the repository root. See [collection pairing and recovery](android.md#pair-your-phone)
and [scanning a set](android.md#scan-a-stack-from-one-set).

### Android dependency checksums

Gradle checks dependencies and build plugins against
[`verification-metadata.xml`](../android/gradle/verification-metadata.xml).
For an intentional upgrade, run the Android checks below with
`--write-verification-metadata sha256` and include `assembleRelease` and
`assembleDebugAndroidTest`. Inspect the diff and verify new artifacts against
their publishers before committing. Keep the Linux, macOS and Windows
AAPT2 checksums when updating the Android Gradle plugin.

Run `python3 packaging/test-android-verification.py` from the repository root
to resolve build plugins and device test tools with an empty Gradle cache.
This needs network access. Caches can hide missing checksums for parent POMs and
imported BOMs. The test then changes a plugin checksum in a temporary copy
and checks that Gradle rejects it offline.

To run this check before pushing Android build or CI changes, add the line
below to your executable `.git/hooks/pre-push` before anything reads stdin.
The hook checks the outgoing branch tip in a temporary directory. If the
Android SDK has an emulator and a compatible system image, it also creates
a disposable virtual device and checks that the emulator can find it.

```sh
bash scripts/pre-push || exit $?
```

The release runtime classpath is locked in
[`app/gradle.lockfile`](../android/app/gradle.lockfile). From `android/`,
refresh the lock after a deliberate dependency change with
`./gradlew :app:dependencies --configuration releaseRuntimeClasspath --write-locks`.
Review the resolved versions together with the checksum changes.

## Verification

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
```

Run the Android checks and build from the repository root.

```sh
cd android
./gradlew ktlintCheck lintDebug assembleDebug testDebugUnitTest
```

Use `cargo fmt` and `./gradlew ktlintFormat` to fix formatting. The same checks
run in CI and fail on warnings from Clippy, the Kotlin compiler, and Android
Lint. Dependency updates and suggestions to move beyond the tested Android
target (API 36) remain visible as hints.
Clippy adds rules for panic-prone code, potentially lossy casts, and discarded
futures without enabling blanket `pedantic` rules. Tests can use direct fixture
access and fail-fast assertions. Keep any necessary lint suppression local and
state why it is safe. Do not mask the existing code with a lint baseline.

The optional public-source smoke tests request the Scryfall catalog and official
price exports. The USD check downloads the Scryfall bulk card file:

```sh
cargo test --locked public_sources_smoke -- --ignored --nocapture
cargo test --locked public_scryfall_usd_smoke -- --ignored --nocapture
```

CI runs the offline instrumentation suite on disposable API 26 and 36
emulators. It checks the test reports and prints gallery, search and summary
timings for 5,000 and 25,000 synthetic positions. The OCR run measures
a first read, repeated reads and model switches on a synthetic card.
Durations are diagnostic
because runner speeds vary. A failed job retains its test reports for seven days.

On a running Android emulator, run the same suite with `cd android && ./gradlew connectedDebugAndroidTest`. The external
reference-image and paired-desktop tests run only when their fixtures are
provided.

The CI configuration builds and tests Linux, Windows, macOS Apple Silicon,
macOS Intel and Android without creating releases. A successful build alone
does not replace checking the window on each desktop or testing a real camera.

The [Security workflow](../.github/workflows/security.yml) runs zizmor on GitHub
Actions workflows, Gitleaks on the Git history reachable from the checked-out
commit, and `cargo audit` on `Cargo.lock`. The RustSec audit also runs weekly so
new advisories surface even when the lockfile has not changed. CI uses read-only
repository permissions and does not persist checkout credentials.

The same workflow checks Android dependencies on pushes, pull requests
and the weekly schedule. OSV findings in the release lockfile fail the job.
A second scan of Gradle verification metadata reports advisories for the
wider set of build and test dependencies as warnings. Scanner errors fail
the job. To run both checks from the repository root, use
`bash scripts/audit-android.sh /path/to/osv-scanner` with OSV-Scanner 2.8.0.

## Test two-way sync on AgentPhone

Use a running AgentPhone on a trusted private network with JDK 21, the
Android SDK, Rust and Python 3. Set `ANDROID_SERIAL` and
`ANDROID_ADB_SERVER_PORT` to the emulator and ADB server shown by
`android-agent-status`. From the repository root run

```sh
python3 scripts/test-android-collection.py
```

The runner uses a temporary application ID, database, TLS key and synthetic
art. It opens temporary listeners on the host loopback and a private IPv4
interface. It automatically approves the fixture phone with a single-use
code. Keep the temporary test directory and test arguments private.

The first address is the emulator’s host alias. The phone requests the active
set with its newly approved credential. After the initial sync,
the test closes that listener and reopens the phone database. It searches
for the German foil by binder, queues an increase and checks discovery of
the new private address and port. Report the **Multicast** result separately
from **Direct transfer**. A network can block mDNS while direct HTTPS works.
Discovery uses UDP 5353. The desktop normally listens on TCP 8766 or an
available port if that port is in use.

The test drops the first successful edit response before the phone records
it, retries the same operation, checks the preview and clears it with a
scanner batch and a removal pending. The scanner submits the batch twice.
The desktop verifies the two decks, surviving variants and original Activity
counts. Ordinary device tests separately cover conflicting edits, restore,
revocation, blocked discovery, local permission failure, interrupted chunks,
a snapshot above 6 MiB, cache reuse, offline removal and translated controls.
The LAN test is skipped by ordinary instrumentation without its fixture.

## Releases

The [Release workflow](../.github/workflows/release.yml) builds five packages.

- Linux x86-64 gets an AppImage.
- Windows x64 gets a ZIP with `sleeveleaf.exe` and license notices. The
  executable links the MSVC runtime statically and has no code signature.
- macOS Apple Silicon (`aarch64`) and Intel (`x86_64`) get separate ZIPs
  containing `Sleeveleaf.app`. Gatekeeper may block the apps because they
  have no Developer ID signature or notarization.
- Android gets a single signed APK.

1. Make sure `Cargo.toml` and `Cargo.lock` match the intended version and the
   checks have passed for the release commit. If you change the manifest
   version, run `cargo update --workspace` to update the lockfile.
2. Push a version tag matching `Cargo.toml`. For example, run
   `git tag -a v0.1.0 -m v0.1.0` and `git push origin v0.1.0`. A version such
   as `0.2.0-beta.1` creates a prerelease draft. The tag starts the builds.
3. After the desktop smoke tests and Android build pass, open **Actions →
   Release → Review deployments**. Check the tag and commit, including changes
   to the workflow and signing script, before approving **android-release**.
   The signing job checks the APK's package name, version and debug flag,
   signs it, then verifies its signature and certificate fingerprint.
4. Check that the draft has the AppImage, the Windows ZIP ending in
   `-x86_64-pc-windows-msvc.zip`, both macOS ZIPs and
   `sleeveleaf-v<version>-android.apk`. Download and
   open the packages on their target platforms, then review the notes and
   publish the draft when ready. The workflow never publishes or changes an
   already published release.

To try the build without pushing a tag, run **Actions → Release → Run
workflow** on a branch. It produces the desktop packages and an unsigned
Android APK as workflow artifacts. It skips signing and draft creation.

### Android signing

The APK uses the Cargo version as `versionName` and the Release workflow's
run number as `versionCode`. A rerun keeps the same code. Publish builds in
run order. If replacing the workflow, keep the next code higher than the
last published one so Android accepts the update.

Only repository administrators can create, move or delete `v*.*.*` tags.
The `android-release` environment accepts those tags only and requires
approval from `olegbespalov` with administrator bypass disabled. The signing
job runs separately from Gradle. Only its signing step receives the two
environment secrets, `ANDROID_KEYSTORE_BASE64` (base64-encoded PKCS#12,
alias `sleeveleaf`) and `ANDROID_KEYSTORE_PASSWORD` (store and key password).
Keep an independent encrypted backup of both outside the repository.
Restore the same key if the secrets are lost. The SHA-256 fingerprint in
the release workflow identifies the certificate required for updates.

To test the signing and rejection checks locally with a disposable key,
run these commands from the repository root.

```sh
(cd android && ./gradlew assembleRelease -PsleeveleafVersionName=0.4.0 -PsleeveleafVersionCode=42)
bash packaging/test-android.sh
python3 packaging/test_release.py
```

## Linux integration

If the Linux AppImage cannot start because FUSE is unavailable, run it with
`--appimage-extract-and-run` from a terminal.

### Application icon

The original [SVG](../assets/brand/sleeveleaf.svg) is the source for the desktop
[PNG](../assets/brand/sleeveleaf.png), the Android About screen, and the Android adaptive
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
- `sleeveleaf://variant/dsk/123/foil/de` opens only the owned German Foil
  copies of that printing. Percent-encode special characters in language
  labels as well.

Links work with your local collection and do not add copies or import
unloaded sets. They open in the running desktop window when a Linux session
bus is available, or launch Sleeveleaf if it is closed. If a chat client
does not pass the link to your desktop, use
`xdg-open 'sleeveleaf://set/dsk'` or pass the quoted URL as the first argument
to the Sleeveleaf executable.

## Localization

Desktop strings use Fluent catalogs in `locales/` with per-message fallback
to English. Android uses string and plural resources in `values`, `values-de`,
and `values-ru`. The interface language does not change card names, Oracle text,
owned languages, or search and scanner matching. Data keys and network fields
are not localized.

## Android scanner sessions

The receiver starts only on request, binds to the selected private IPv4
interface, and stops when the receiving screen closes or after ten minutes.
The phone uses its [saved pairing](collection-sync.md#scanner-sessions)
to request the temporary certificate fingerprint and bearer token.
The scanner listener exposes only the set index and batch submission. A submitted
batch is committed with its UUID in the same SQLite transaction. Repeating the
same submission returns the same acknowledgement without increasing counts.

## Android collection pairing

Turn on **Settings → Android collection sharing** on the desktop and choose
**Pair a phone**. On Android, scan the collection QR code during setup or
open **Sync** from the top bar. Approve the phone on the desktop. Android verifies the pinned desktop
public key during TLS before sending the one-time pairing secret.

On the phone, tap **Download collection** in Collection for the first copy.
The Sync screen shows the last successful transfer and pending edits.
Opening it does not start a transfer. An unchanged collection skips the card
download. If a transfer is interrupted, tap **Sync now** to retry. The phone
keeps the previous collection until a complete snapshot has been validated.

Open **Collection** to browse the saved variants offline. Combine search
with summary shortcuts and filters. **Sets** opens the same gallery scoped
to one album. The Android collection database upgrades its local search
and sort index on open, including the pending edits. A sync with a desktop
that supports the [gallery extension](collection-sync.md#offline-gallery-extension)
fills in the extra display fields. The **Scanner** keeps its own draft and
receiver.

After restarting the desktop, turn on sharing again. Android
encrypts its per-device credential with Android Keystore and stores the
pairing outside backups. A new desktop key or a revoked credential calls for
another QR. Re-pairing preserves the original collection binding and does
not move changes to a different collection. **Clear saved connection** asks
for confirmation and removes the phone's collection pairing independently
of the scanner draft.

See the [sync protocol](collection-sync.md) for address discovery and
offline edits, or the [Android guide](android.md#sync-changes-with-your-computer)
for steps to resolve conflicts and reconnect.

## Local data and bundled assets

The desktop builds a local gallery cache on the first launch after upgrading
to database schema 4. It keeps translations for owned collector numbers and
cards referenced by Activity. Opening an album, starting batch entry or
starting the scanner receiver loads the full set from the canonical catalog. Catalog
updates invalidate that set's cache. Backups omit the cache and the desktop
can rebuild it offline.

Schema 6 adds a local collection ID, a restore generation and a sync revision
for every owned position. Older builds that support only schema 5 cannot
open an upgraded database. The upgrade keeps existing quantities, dates,
deck links and Activity intact. Undo restores the previous Activity revision
and gives the position a fresh sync revision so an offline edit can detect
the change.

Schema 9 indexes printing IDs by set for Android conflict replies. The
upgrade builds this index from saved catalogs. A restore rebuilds it
from the incoming catalogs. Desktop builds supporting only schema 8 or
earlier cannot open the upgraded database.

The [collection sync protocol](collection-sync.md) uses these values to
identify stale edits. Backup format 2 stays unchanged. Restoring a backup
keeps the destination's collection ID and replaces the generation in the
same transaction as the inventory, even when restoring the same file twice.

Keep collection databases, card images, photos, downloaded card data, and
price guides out of the repository and distributed builds. Use synthetic data
in checked-in tests. The application code is [GPL-3.0-only](../LICENSE).
When distributing builds, provide access to the corresponding source for the
exact build version and include the GPL text and applicable third-party
notices. See the [credits and notices](../README.md#sources-and-notices).
