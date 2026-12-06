# Sleeveleaf

## Start here

- Read [README.md](README.md) for user workflows, development setup, and sources. Run `git status --short --branch` before editing. The working tree may contain decisions from another chat that are not in the last commit.
- Keep code, documentation, and the default interface in English. Update this file when an agreed project constraint changes. Use Git and the current code for implementation status rather than duplicating a task log here.

## Commit messages

- Write for someone reading the history without the diff. Use a short subject that says what changed. If the reason is not clear from the subject, add a sentence or two in the body explaining why the change was needed. Skip file lists and generic summaries.

## Product and interface

- Sleeveleaf is a free, local-first Magic: The Gathering collection for paper cards. The first screen lets the user look up and add a card by name without loading a set. Owned cards from different sets belong to one desktop collection. A set is printing metadata and has a separate album view. Desktop uses Rust, Iced without a WebView, and SQLite. Target Linux, Windows, and macOS. Android uses Kotlin, Compose, CameraX, and Tesseract4Android as a scanner and outbox for one set at a time. The desktop is the source of truth. A full mobile catalog, two-way editing, and cloud accounts are outside the current scope.
- Keep the interface compact. The desktop collection and set galleries show only owned cards and finishes. Preserve combinable search and filters. Set progress counts distinct collector numbers. The summary counts owned copies by type and rarity regardless of filters. A multi-type card counts under each applicable type but only once in the total copies.
- Use the album gallery for the collection without a collection title. A set is an optional filter on the collection and has a separate owned-card album. Keep the full set reference catalog available for batch entry, Android scanning and MCP searches, without exposing full-catalog browsing in the desktop galleries. Sort the collection by latest addition first, including increases to an existing quantity. Leave pre-existing dates unknown rather than inventing a date on upgrade.
- Give each finish its own gallery entry and detail view. Use the same type and rarity icons as the collection summary, plus icons for actual colors and premium finishes. Show the year and linked artist credits under the image and only the selected finish's dated Trend quote in details.
- In card lookup results, reuse the detail icons for known rarity, types, and colors. The selected printing determines the copy's language. Keep finish controls on the review screen. Use a Foil switch for a printing available in nonfoil and foil, and an explicit choice when the selection includes Etched.
- Put note and custom faction editing in the card actions menu. Show a saved plain-text note below the copy count and keep it local to its set, collector number, and finish. Leave faction overrides shared across finishes and languages.
- Give Rare a gold outline and Uncommon a silver outline. Preserve the iridescent sweep on Foil, including over metallic outlines. Animate these accents only while hovering over the gallery artwork and continuously while viewing details. Keep them outside the art.
- Keep a copy's language, finish, and quantity explicit. Support any card language, including manual labels when Scryfall lacks that localization. Search by collector number, English name, and available printed names. Never present reference art as an exact match for another language.
- Allow creating copies offline without a catalog printing ID in the desktop app and in atomic, retry-safe MCP batches. Keep unknown set codes and collector numbers unset. Do not invent missing catalog details or send manual-only printings to the Android scanner.
- Localize all user-visible strings, including errors and accessibility labels. Use Fluent in `locales/` on desktop and Android strings and plurals resources. English is the first-launch language and fallback. The UI language must not change card languages, search results, or stored copies. Do not localize storage or protocol keys.
- Use actual card colors, not Commander color identity. Recognize established factions from supported card emblems and allow a local override per collector number. Do not infer faction from color alone.
- Ship new or changed card-adding, search, and filtering capabilities in the local MCP tools in the same change as the desktop feature. Reuse the same collection rules, document the MCP contract, and cover the behavior through MCP tests. Keep MCP opt-in over stdio and backed by the desktop collection.

## Data and synchronization

- Fetch catalog data and unmodified images through Scryfall. Cache data locally and respect the provider's API rules and the Wizards Fan Content Policy. The English Oracle wording is cached with the loaded set for offline reading. **Refresh card details** updates metadata without replacing inventory. Do not substitute localized printed text for Oracle text.
- Cache artist credits and release year per printing. The refresh icon fills missing details without confirmation and requires confirmation before replacing different cached values. Keep inventory and local overrides unchanged.
- Do not put downloaded card data, Oracle text, card art, prices, collection databases, or photos into Git or distributed builds. Use synthetic data for checked-in tests. Keep third-party notices and keep application licensing separate from card data rights. Do not publish a repository or release without explicit authorization.
- Cardmarket price sync is off by default. Desktop checks the official public guide automatically at most once in 24 hours while enabled. **Refresh price** can check earlier on request and fills in missing Cardmarket product metadata without changing inventory. Use conditional requests when a guide is cached, limit repeat checks, and respect server-requested retry delays. Display dated EUR estimates separately by finish, not language. A failed refresh must keep the previous quotes.
- Keep the latest successful price guide available for not-yet-owned printings so add review can show a quote without another guide download. Resolve a missing localized product only from the same printing's English metadata. Keep cached batch adding offline for card metadata and refresh partially cached sets by lookup identifiers.
- Android can recognize collector numbers and suffixes offline after receiving the set index. English and German titles are secondary signals. Allow manual corrections and keep photographs in memory only.
- Android pairing uses an opt-in temporary QR/HTTPS session on the private LAN with a certificate fingerprint and bearer token. Keep the versioned index minimal and exclude artwork, prices, Oracle text, and desktop inventory. The phone retains the draft until desktop acknowledgment. Retry the same batch ID without adding duplicate copies.

## Verification

- Automated tests are required for new or changed behavior. Cover new features with behavior tests and bug fixes with regression tests.
- Test observable behavior and stable contracts, not implementation details. Use focused assertions and only the fixture data the scenario needs. Adding functionality without changing an existing contract should require new tests, not edits to existing ones. Update an existing test's expectations only when the behavior it protects changes intentionally.
- Desktop: `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked --all-targets`. For GUI changes, launch with `cargo run --locked` and check on Pop!_OS using a test collection.
- Android: run `./gradlew ktlintCheck lintDebug assembleDebug testDebugUnitTest` from `android/` with the checked-in wrapper, JDK 21, and Android SDK and Build Tools 36. See the README for device tests.
- Keep Clippy, Android Lint, and Kotlin compiler warnings blocking in CI. Prefer fallible handling of external input over panic paths. If a lint needs an exception, keep it local and explain the invariant. Do not add a blanket suppression baseline.
- Verify Android in the local AgentPhone emulator. Do not use a physical phone without an explicit request. Report emulator OCR on reference scans separately from physical camera testing. Treat Windows and macOS as verified only after building and launching on those platforms.
