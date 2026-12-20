# Sleeveleaf on Android · Offline collection and two-way LAN sync

This development plan covers offline browsing and editing alongside the
one-set scanner. For setup and everyday use, see the [Android guide](android.md).
See the [collection sync contract](collection-sync.md) for wire formats and shared fixtures.

## What the first version should do

At home, sync the collection over the local network. Away from the computer,
open Sleeveleaf in airplane mode, search for a card by its printed name, and
see how many copies you own in each language and finish. Check which binder
holds the card. Open its details, then return to the same place in the results.
Change a quantity or remove a variant on the phone. Back home, open **Sync** and tap **Sync now**.
Both devices show the changes made on either side. If both devices changed
the same position, review the conflicting values before replacing either.

The first milestone below is an internal integration test. The first
user-facing release includes **both directions**, including deletion.

## Pair once, even when the IP changes

1. Enable collection sync on the desktop and scan a short-lived, single-use
   QR code containing the desktop key fingerprint and a pairing secret.
   Confirm the phone on the computer. Remember the desktop's public
   key and issue a revocable credential for that phone. Keep keys local and
   outside backups. The desktop serves only while open with sync enabled on
   the selected private network.
2. On **Sync**, try the last address and look up the service with mDNS/DNS-SD
   through [Android NSD](https://developer.android.com/develop/connectivity/wifi/use-nsd).
   Verify the trusted key over HTTPS before sending credentials or edits.
   Record the new address only after verification. An address or service name
   alone never identifies the desktop.
3. If multicast is blocked, allow entering the current private address and
   port shown on the desktop. Apply the same identity check. If the desktop
   is unreachable, keep edits queued. Handle denied [local network access](https://developer.android.com/privacy-and-security/local-network-permission)
   separately from an offline computer.
4. On key mismatch, refuse that peer and keep looking for the paired one.
   A changed identity or revoked credential requires explicit pairing.
   Never move pending edits to another collection. Revocation blocks future
   access. Offer local removal of cached data separately and warn about
   unsent edits.

## One pairing, separate scanner transfers

Use the approved phone pairing for both Sync and Scanner. While receiving
is active, the [paired phone](collection-sync.md#scanner-sessions) can
request temporary access to one set. Keep the receiver's ten-minute
lifetime and its own credentials for `/v1/catalog` and `/v1/batches`.
Starting the receiver alone must leave collection sharing off.

Keep the Android application ID and preserve the [scanner draft](../android/app/src/main/kotlin/io/sleeveleaf/scanner/DraftOutbox.kt)
through upgrades, navigation, sync and clearing the mobile collection.
A pending scan is visible in Scanner only. Acknowledgement settles the draft.
The collection shows the new copies once they arrive from the desktop.
This keeps a lost acknowledgement and a retried batch from inflating counts.

## How changes converge

The desktop commits the shared collection. Android keeps the last confirmed
snapshot and a durable queue of local edits. Show both together so edits are
visible immediately, including offline. Only the desktop resolves the final
inventory, Activity and deck membership in a transaction.

1. **Edit.** For an existing position, store the exact key, original version,
   desired quantity or removal and a unique operation ID. Collapse repeated
   unsent edits to the same position. Once sent, freeze that request until
   its outcome is known. Keep later edits separate. A new manual card gets
   a temporary ID until the desktop returns the saved key. If the user
   removes an unsent new card, cancel the creation locally.
2. **Push.** Check the collection identity and restore generation. For each
   operation, check for a matching receipt before checking the position
   version. Repeating the same ID and payload returns the original outcome.
   Reject reuse with different data. Commit the change and receipt together.
3. **Resolve.** Apply independent edits even if another position conflicts.
   For a stale edit show the original count, the phone's intent and the
   current desktop value. Offer keeping the desktop value or explicitly
   submitting a revised edit against the new version. Require confirmation
   for deletion. Never silently recreate a removed position.
4. **Pull.** Fetch a fresh snapshot after processing edits. Validate it in
   staging, then replace the confirmed data and retire covered edits in one
   local transaction. Preserve unresolved edits. If an acknowledgement or
   download is lost, retry with the same IDs. Never apply a pending increase
   twice when displaying the refreshed collection.

| Concurrent actions | Expected outcome |
| --- | --- |
| Phone changes 2 to 3, desktop edits another card | Both changes survive |
| Phone removes 2 copies, desktop increases 2 to 3 | Keep 3 until reviewed. Show that removal would now delete 3 |
| Desktop deletes a position the phone edited | Report the missing position. Leave other languages and finishes intact |
| Desktop commits an increase, connection drops before reply | Retry returns the receipt. One increase and one Activity entry |
| Desktop restores a backup while edits are queued | Invalidate the old generation, fetch a new baseline and review pending edits before resubmission |

Use the existing [Activity](../src/store/activity.rs) and [restore](../src/store/backup.rs)
behavior as test cases. Undo can reinstate an earlier revision, and backups
can restore older receipts. Give sync its own version tokens covering legacy
positions, removal and recreation, deck link changes and undo. Rotate the
restore generation atomically on restore. Do not rely on device clocks.

## What travels from desktop to phone

- Start with a complete snapshot of owned positions and the display data they
  need. This handles deletes, undo, restored backups and edits made through
  MCP without a change log. Skip downloading an identical snapshot. Measure
  transfer size and time before implementing incremental updates.
- The desktop reads one consistent [SQLite snapshot](../src/store.rs).
  Give each transfer an immutable manifest with a source ID, format version,
  content ID, record counts and checksums for bounded chunks. A desktop edit
  during transfer belongs to the next sync. Release the database transaction
  before waiting for the phone.
- Preserve exact inventory keys (printing ID, actual language and finish).
  Export a separate grouping key for [gallery rows](../src/album.rs).
  Two local cards without set or number must remain distinct. Preserve number
  suffixes, custom language labels, unknown dates and reference artwork labels.
  Include localized search names without creating extra owned positions.
- Send artwork separately. Reuse [cached desktop previews](../src/card_art.rs)
  by content ID. A missing image must never block a text search or a sync.
- Keep full set catalogs, credentials, database files, backups and scanner
  photos out of the collection transfer. Keep private notes on the desktop.
  Use synthetic records and images for all fixtures.

## Work breakdown

Each task links to its GitHub issue. **Needs** lists the prerequisites for
finishing it. Start against shared fixtures wherever a live peer is missing.

### A · Prove that the phone can browse the collection offline

| ID | Task | Needs | Done when |
| --- | --- | --- | --- |
| P1 | [Define the sync contract and shared fixtures](https://github.com/olegbespalov/sleeveleaf/issues/10) | — | Rust and Kotlin agree on pairing, snapshot records, edit requests, receipts, conflicts and incompatible versions. Include the examples below and define the Android repository interface. |
| N1 | [Desktop · Pair and manage devices](https://github.com/olegbespalov/sleeveleaf/issues/13) | P1 | Settings offers opt-in sharing, one-time QR, device approval, revocation and stop. Restart preserves trust. Scanner and collection credentials fail on each other's endpoints. |
| N2 | [Android · Pair and reconnect](https://github.com/olegbespalov/sleeveleaf/issues/14) | P1 | The phone saves its credential securely, verifies the desktop key and reconnects after restart. A fake peer at the previous address receives no credentials. |
| N3 | [LAN · Discover an address change](https://github.com/olegbespalov/sleeveleaf/issues/19) | N1, N2 | Change IP and port, then sync without pairing again. Test two desktops, disabled multicast, manual address entry and denied network access. |
| D1 | [Desktop · Version inventory changes](https://github.com/olegbespalov/sleeveleaf/issues/11) | P1 | Existing and new positions have durable versions. Test desktop, MCP, CSV, scanner, deck changes, undo, removal and recreation, migration and restore. |
| D2 | [Desktop · Export a consistent owned collection](https://github.com/olegbespalov/sleeveleaf/issues/12) | D1 | Export owned positions, names, set progress, dates, locations, a flag for deck membership and display metadata. A concurrent write cannot mix versions. Empty and multi-chunk snapshots work. |
| A1 | [Android · Add collection navigation](https://github.com/olegbespalov/sleeveleaf/issues/16) | P1 | Collection, Scanner and Sync are reachable. Browsing works without camera permission. Upgrading with an unsent scanner draft preserves it. |
| A2 | [Android · Store and query the collection locally](https://github.com/olegbespalov/sleeveleaf/issues/15) | P1 | Import a fixture into private SQLite storage. Validate IDs, counts, checksums and limits. A crash, insufficient space or unsupported format leaves the prior snapshot intact. |
| A3 | [Android · Browse and find owned variants](https://github.com/olegbespalov/sleeveleaf/issues/17) | A1, A2 | A scrolling gallery opens details with quantity, language, finish, set, number, year and location. Search by name, printed name, number or location, combine set, language and foil filters, and retain position on Back. |
| S1 | [Connect the first end-to-end download](https://github.com/olegbespalov/sleeveleaf/issues/18) | N1, N2, D2, A2 | Tap Sync and see the last success time. Retry after disconnect, skip unchanged data and distinguish an empty collection from a failed download. Restart in airplane mode and verify the same records. |

**Internal demo** — S1 + A3. Start with a synthetic collection on Pop!_OS,
pair AgentPhone, sync, close the desktop and find the German foil by binder.
Use the direct address first so development can continue while N3 is underway.

### B · Ship two-way editing

| ID | Task | Needs | Done when |
| --- | --- | --- | --- |
| D3 | [Desktop · Apply phone edits transactionally](https://github.com/olegbespalov/sleeveleaf/issues/20) | D1 | Validate versions and quantities. Reuse manual entry for new cards, return the saved key, change counts or delete a position. Write a receipt atomically. Increases enter Activity exactly once. Removing the last copy clears only applicable deck links and unused locations. |
| D4 | [Desktop · Expose edits to paired devices](https://github.com/olegbespalov/sleeveleaf/issues/21) | D3, N1 | The API returns per-operation results and current conflict values. Refresh open galleries, decks and Activity after a commit. Reject revoked devices and stale restore generations. |
| A4 | [Android · Persist pending edits](https://github.com/olegbespalov/sleeveleaf/issues/22) | A2 | Offline edits survive restart. Test repeated taps, cancellation before send, a lost reply and another edit during sync. Keep the queue separate from scanner drafts and scoped to the paired collection. |
| A5 | [Android · Edit quantities and delete](https://github.com/olegbespalov/sleeveleaf/issues/23) | A3, A4 | Offer plus, minus, exact count and removal. Show the affected language, finish, quantity and deck impact before removing the last copy. If a tile groups several positions, require choosing the exact one. Pending removals remain reviewable. |
| A6 | [Android · Add a new card offline](https://github.com/olegbespalov/sleeveleaf/issues/24) | A1, A4, D3 | Support manual entry with optional set and number, actual language, finish and quantity. Resolve a temporary local ID to the committed position. Retry creates one addition. Keep the one-set scanner available. |
| S2 | [Sync pending edits and reconcile replies](https://github.com/olegbespalov/sleeveleaf/issues/25) | S1, D4, A4 | Run push and pull as one user action. A dropped response or app restart never duplicates a change. Failed edits remain visible and unrelated changes converge. |
| A7 | [Android · Resolve conflicts](https://github.com/olegbespalov/sleeveleaf/issues/26) | S2, A5 | Display both versions, review deletion or recreation, and retry against the latest state. Handle a second concurrent edit, restored backup and revoked pairing without discarding local work. |
| I1 | [Verify the first release and document it](https://github.com/olegbespalov/sleeveleaf/issues/28) | N3, A6, A7, V1 | Run the scenarios below, including offline restart and scanner retries. Document pairing, permissions, conflict choices, data removal and recovery in the README and development guide. |

### V · Bring browsing closer to desktop

V1 covers the preview cache. V2–V9 extend the offline collection.
Follow [desktop collection behavior](collection.md) and reuse the Android
gallery for each scope. Each task includes its own versioned data extension,
import and UI tests. Agree on any expansion of the current Android data
scope in [AGENTS.md](../AGENTS.md) before sharing additional fields.

| ID | Task | Needs | Done when |
| --- | --- | --- | --- |
| V1 | [Cache artwork over the LAN](https://github.com/olegbespalov/sleeveleaf/issues/27) | D2, A3, N1, N2 | Transfer available previews separately, resume missing images, reuse unchanged files, label reference art and support offline placeholders. Clearing images preserves edits. |
| V2 | [Add summaries, filters and sorting](https://github.com/olegbespalov/sleeveleaf/issues/29) | A3, D2 | Match desktop totals and badge shortcuts before filtering, including Etched, tokens, multicolor and unknown values. Combine color, rarity, type, faction, year, universe and artist. Sort by date, name, year and quantity. |
| V3 | [Browse sets and albums](https://github.com/olegbespalov/sleeveleaf/issues/30) | V2 | Search owned sets by name or code, filter by universe and sort by year or completion. Count distinct numbers, hide unknown percentages and preserve full album totals. |
| V4 | [Expand card details](https://github.com/olegbespalov/sleeveleaf/issues/31) | A3, D2 | Show faces, mana, English Oracle text, artists and related owned variants and printings. Swipe in filtered order and zoom available art. |
| V5 | [Search rules and card properties](https://github.com/olegbespalov/sleeveleaf/issues/32) | V2, V4 | Match Oracle phrases, keywords, subtypes, mana value and combat ranges offline. Verify multi-face matches and variable stats against desktop fixtures. |
| V6 | [Show saved prices and estimates](https://github.com/olegbespalov/sleeveleaf/issues/33) | V2, D2 | Use one desktop source, date and currency. Show per-finish quotes, totals, priced-copy coverage and price sorting with missing quotes last. |
| V7 | [Browse decks](https://github.com/olegbespalov/sleeveleaf/issues/34) | V2 | After extending the collection contract to cover decks, show overlapping and empty decks with exact position links. Editing inventory updates affected decks without duplicating copies. |
| V8 | [Add quick search](https://github.com/olegbespalov/sleeveleaf/issues/35) | V3 | Rank exact names and set/number above approximate matches. Open owned variants, sets and available decks offline. |
| V9 | [Browse Activity](https://github.com/olegbespalov/sleeveleaf/issues/36) | S2 | Show original batch quantities, breakdowns and undone status. Keep historical rows out of current inventory. Leave undo on the desktop. |

## Scheduling

- **First** — finish P1 together. Agree on sample requests and responses,
  position identity and the phone's data interface before splitting work.
- **Four parallel tracks** — desktop storage (D1 → D2 → D3), desktop network
  (N1), Android data (A2 → A4) and Android interface (A1 → A3). Start N2
  alongside N1 if capacity allows. Use a fake repository for A3 until A2 lands.
- **Integrate** — N3, S1, D4 and A5 can progress independently once their
  inputs exist. V1 and the browsing tasks can proceed alongside S2 and A7.
  Keep one owner for schema migrations and one for the Android navigation shell.
- **With one developer** — P1 → D1 → D2 → N1 → N2 → A2 → A1 → A3 → S1 →
  N3 → D3 → D4 → A4 → A5 → A6 → S2 → A7 → V1 → I1.
  Then V2 → V3 → V4 → V5 → V6 → V7 → V8 → V9.

## Shared acceptance example

Use the same fictional collection in Rust and Kotlin tests. An album has ten
known numbers. Number `7a` has two English nonfoil copies in Box A, one German
foil in Binder B and one German etched copy in Binder C. Include a second
album and two unnumbered manual cards outside this album.

| Action | Expected result |
| --- | --- |
| Open the first album | Three tiles, one unique card, four copies, two foil copies, 10% completion |
| Select German and tap the foil count | Two tiles. The album totals and completion stay unchanged |
| Search the collection for Binder B | Only the German foil appears |
| Remove the etched copy on desktop, then interrupt sync | The phone still shows the previous four copies after restart |
| Retry, then sync again without edits | Two tiles, three copies and one foil in the album. No duplicate rows |
| Restore an empty collection on desktop and sync | A confirmed empty snapshot clears the gallery. An interrupted transfer never does |

For the first release, repeat with the German foil linked to two decks.
Increase it offline, reconnect after a desktop address change, and drop the
reply after commit. Retry, verify both deck counts and one Activity addition,
then remove that variant on the phone and sync. Both decks lose that link.
The English copies and the German etched copy stay intact.

Run the [project checks](development.md#verification) for each affected
platform. Cover visible states and errors in English, German and Russian.
Run device tests against a temporary desktop database using AgentPhone.
Report direct-address transfer and multicast discovery separately. Test
phone and desktop restarts, invalid credentials, partial downloads and a
collection larger than the scanner client's 6 MiB response limit.
