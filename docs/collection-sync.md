# Android collection sync v1

For pairing, syncing, and troubleshooting, see the [Android guide](android.md).

This document defines the [wire protocol](https://github.com/olegbespalov/sleeveleaf/issues/10)
between the desktop and Android apps.
The [implementation plan](android-collection-plan.md) tracks the server,
local database, network client and screens separately. One pairing covers collection sync and
[scanner sessions](#scanner-sessions). Each has its own outbox.

## Messages

Both [Rust](../src/collection_sync.rs) and [Kotlin](../android/app/src/main/kotlin/io/sleeveleaf/collection/CollectionProtocol.kt)
read the same [examples](../fixtures/collection-sync). A control message is
UTF-8 JSON with exactly two fields, `protocol` set to
`sleeveleaf.collection/1` and `body` containing the payload for that route.
Use canonical lowercase hyphenated UUIDs and integer counts. Keep field names,
enum values and IDs independent of the interface language.

| HTTPS request | Request body | Successful response |
| --- | --- | --- |
| POST `/collection/v1/pair` | PairRequest | Paired |
| GET `/collection/v1/scanner` | — | ScannerSession or HTTP 204 |
| GET `/collection/v1/source` | — | Source |
| GET `/collection/v1/manifest` | — | Manifest |
| GET `/collection/v1/snapshots/{snapshot_id}/{index}` | — | One JSON array of positions, gzip encoded |
| POST `/collection/v1/edits` | One Edit | One EditReply |
| POST `/collection/v1/previews` | Source and printing IDs | Source and a map of content hashes |
| GET `/collection/v1/previews/{id}/{hash}` | — | JPEG bytes |
| GET `/collection/v1/zoom/{id}/{hash}` | Gallery digest in the path | Larger JPEG preview, when available |

Use `application/json`. Reject unsupported protocols before applying data,
even when the body looks familiar. Never send collection credentials to a scanner endpoint.
Return HTTP 400 for malformed messages, 401 for invalid credentials,
403 for denied approval, 409 for an incompatible protocol, 410 for an
expired snapshot and 413 for an oversized request. An unavailable route
on an older peer must leave local state intact. Use HTTP 200 for a valid
per-edit outcome, including a conflict. A missing or unreadable reply
leaves delivery unconfirmed.

## Pairing and discovery

See [pairing.json](../fixtures/collection-sync/pairing.json). Each named
example is a separate message. The QR carries the current private HTTPS
endpoint, the SHA-256 digest of the desktop public key (DER SubjectPublicKeyInfo,
lowercase hex), and a short-lived single-use secret. Verify the pinned key
before sending the secret and phone name. After desktop approval, issue a
device ID, a per-device revocable bearer credential and a source.
Keep credentials out of URLs, logs, discovery records, exports and backups.

On the desktop, open **Settings → Android collection sharing**, select a
private address and turn on sharing. **Pair a phone** shows a code valid
for two minutes. The first matching request consumes the code and waits
for approval within the same two minutes. If time runs out or the reply
is lost, start again with a fresh code. Use **Revoke access** next to a
paired phone to invalidate its credential.

The desktop starts with sharing off. Turning it off or closing the app
stops the listener and cancels pending pairing. The key and approved grants
survive restarts and restores of the same desktop collection. The key lives
in a private file beside the live database. The database holds credential
hashes. Full collection backups carry neither.

Send the credential as `Authorization: Bearer <credential>` on every
collection request after pairing. Bind the credential to the collection.
Scanner and collection credentials are never interchangeable.
Use `GET /collection/v1/source` to validate a saved credential and read the
current collection ID and generation before syncing. The reply uses the
same message envelope as pairing. An authenticated response with the
`Sleeveleaf-Edits: 1` header advertises support for the v1 edit endpoint.
Check it on every sync before freezing any edit. Without it, pull the
snapshot and keep unsent changes editable and cancellable. Never unfreeze
a request that might already have reached the desktop. If a sent addition
for this collection and generation still lacks a receipt, defer a read-only
download. The snapshot cannot tell whether it includes the addition. Keep
the previous snapshot and sync time until the request can be retried.

Try the last private address first. On an unreachable host or failed TLS
handshake, use Android NSD to find `_sleeveleaf._tcp.local.` services.
The desktop announces a random session name and the actual listener port
on the selected interface only. An explicit address bypasses discovery.
Verify the same pin for discovered and manually supplied endpoints. Never
follow redirects or send credentials to a peer selected by name or address
alone. Save an address only after an authenticated source response matches
the paired collection ID. Changing IP or port preserves trust. A new key
requires pairing. Only retry other candidates before submitting any edits.

## Scanner sessions

Before loading a set or submitting a batch, use the saved desktop key
and device credential to request `GET /collection/v1/scanner`. When
collection sharing is off, only this route serves data. A sync probe at
`/collection/v1/source` returns HTTP 503 with an empty body.
The listener uses the same desktop key, port
selection and discovery as collection sharing. Closing the receiving
screen or reaching ten minutes ends access.

An authenticated request returns HTTP 204 when no set is active on the
sharing listener. Otherwise the message body contains `source`, `set`
(the set code) and `session`. The latter contains `version` 1, the private
HTTPS `endpoint`, the SHA-256 certificate `fingerprint` and a temporary
bearer `token`. Both hex strings are lowercase. Keep this response in
memory and use only the temporary token for the separate scanner routes
`/v1/catalog` and `/v1/batches`.

Check the collection ID and set before sending. Keep a draft for another
collection or set unchanged. Older drafts have no collection ID and acquire
one when refreshed or sent. Preserve the batch ID across retries.

## Download a confirmed snapshot

A source combines a stable `collection_id` and a `generation` that changes
atomically on backup restore. Scope all snapshots and operations to both.
Do not replay edits from another collection or a prior generation.

1. Read the [manifest](../fixtures/collection-sync/manifest.json) from a
   consistent desktop snapshot. The entire `snapshot_id` must match
   `[A-Za-z0-9_-]+` even for an empty collection. It occupies one URL path
   segment and identifies immutable content, including display metadata.
   Reuse it for unchanged content within a generation. If the confirmed
   source and snapshot ID both match, skip the chunk requests. Review outstanding
   edits after a generation change, even if the collection looks identical.
2. Fetch chunks in manifest order, starting at index zero. The requested
   path and manifest identify the format of the raw array. Send
   `Content-Encoding: gzip` for chunks. Limit the **decompressed** stream
   to the declared byte count, at most 1 MiB per chunk. Stop on overflow
   before buffering the whole response. Hash the exact uncompressed bytes
   with SHA-256, including any final newline. Compare the lowercase hex
   digest, byte length and number of positions before accepting the chunk.
   The Android importer accepts up to 4 MiB of manifest JSON, a snapshot ID
   of up to 128 characters, 256 MiB of uncompressed chunks in total and
   250,000 positions. The manifest source must match both IDs read from the
   authenticated source endpoint.
3. Stage the rows in private storage. Reject duplicate position keys both
   within a chunk and across chunks, even if quantities differ. Reject
   missing or extra chunks, bad digests, invalid counts and mixed snapshots.
   Publish only once the full transfer and all checks succeed. An empty
   snapshot has zero positions and an empty chunk list. A download that
   stops after [chunk 0](../fixtures/collection-sync/chunk-0.json) of the
   example is incomplete until [chunk 1](../fixtures/collection-sync/chunk-1.json)
   arrives. The desktop retains up to two snapshots for ten minutes. If a
   chunk request returns 410, retry with a fresh manifest.
4. Switch the confirmed data and retire covered operations in one local
   transaction. Keep unresolved edits and the scanner outbox. Update the
   last successful sync time even when the snapshot is unchanged.

### Position identity

| Field | Meaning |
| --- | --- |
| `key` | Exact inventory key of printing ID, actual owned language and finish (`nonfoil`, `foil` or `etched`). Preserve manual language labels. |
| `revision` | Opaque desktop version of this position. Change it on quantity, deck membership or storage location changes, undo and recreation. A move affects every position sharing the location. Never infer freshness from a timestamp. |
| `group_id` | Desktop grouping identity for a set and collector number. A gallery tile groups by this ID, language and finish. Keep unrelated unnumbered entries distinct. |
| `quantity`, `in_deck` | Owned count from 1 to 1,000,000 and whether deletion affects any deck. No deck list is required. |
| `set`, `set_name`, `set_size`, `collector_number` | Nullable set code, name, full size and printed number with suffix. Never expose an internal grouping ID as a printed number. |
| `set_owned` | Desktop set progress numerator, counted once per collector number. Repeat it for each position in a known set. It can be present when the full set size is unknown. Omit it for entries without a set. |
| `name`, `printed_name`, `search_names` | Display name, optional localized name and searchable aliases. Aliases never create inventory positions. |
| `release_year`, `last_added_at`, `location` | Nullable printing year, UTC Unix milliseconds and storage location. |
| `reference_art` | True when the representative printing uses a different language from the copy. |
| `gallery_v1` | Optional display fields negotiated when requesting the manifest. |

When a legacy position is missing its cached printing, use its printing ID
as the display name and leave unknown metadata empty. Keep the exact key and
revision so the position remains editable. Include the position's own names
when they are known. Additional search aliases are bounded and omit deleted
manual cards.

Emit explicit nulls for unknown position fields. Keep bytes for images,
unowned catalogs, private notes and scanner photos out of the snapshot.
Transfer previews independently after publishing the snapshot.

### Offline gallery extension

Android sends `Sleeveleaf-Gallery: 1` with the manifest request. The desktop
includes `gallery_v1` in each position with cached printing data. Requests
without this header, edit conflict replies and the scanner keep their
original formats. The snapshot digest covers the new fields. An older
desktop can ignore the header and Android can still import the collection.

The extension uses the desktop's snake_case type, rarity, color and
franchise keys. It contains the following fields.

- `types` lists all card types. `token` selects the token bucket and
  suppresses `rarity`. Both tokens and other cards keep their types.
- `colors` contains actual colors. An empty array means colorless and
  null means unknown. A multicolor card matches each of its colors but
  counts only once in the multicolor total.
- `factions` includes the effective labels after local overrides.
  `artists` includes credits from all faces.
- `universe` is `magic`, `unknown` or an individual franchise key.
  The desktop classifies each printing so one set can span several worlds.
- `set_year` is the nullable year of the set. `counts_for_progress`
  marks numbers eligible for the desktop's set total. Android counts
  distinct eligible numbers before gallery filters. A manual addition
  can reuse eligibility for the exact set and collector number in the
  confirmed snapshot, even after removing the last saved copy locally.
  A different language or finish does not change eligibility.
  For older snapshots, use the saved `set_owned` or omit the percentage if
  unavailable. With no set size, count each distinct owned number and
  each unnumbered group once across languages and finishes.
  No checklist is transferred.

### Offline library extension

Android also sends `Sleeveleaf-Library: 1` on the manifest request. This
opts into the gallery fields and two additional objects. An older desktop
can ignore the new header. A gallery-only client continues to receive
the gallery-only format. Neither edit replies nor the scanner negotiate
this extension.

- Manifest `library_v1` contains `decks` (UUID to name, including empty
  decks), `market` (`cardmarket` or `scryfall`) and `history` (chunk descriptors).
- Position `details_v1` contains the exact position's deck UUIDs, optional
  `quote` in integer cents with market, currency and date, plus saved
  `faces`, `costs`, `rules`, `artists`, `keywords` and card-level `mana` value.
  Only the selected market and exact finish can supply a quote. Cardmarket
  uses EUR and Scryfall uses USD. Android never downloads a price guide.
- A face carries an optional name and type line, its types and subtypes,
  and printed power and toughness as strings. Match English rules within
  one section, ignoring case and whitespace differences. Rules without a
  unique face heading on a split card stay separate.
- `reprints` and `linked` are ordered lists of owned group IDs resolved
  by desktop. Android looks up visible variants across the whole local
  collection, including pending removals, before showing links.

Download history immediately after inventory using consecutive chunk
indices, even if inventory is empty. The history descriptors use the same
size and digest checks. Their `positions` field counts batch records and
does not contribute to manifest `position_count`. Each batch has a
descending numeric `id`, desktop local `time`, `undone` flag, original
position count and desktop summary `counts` for the quantities added.
History cannot create inventory or edits. The snapshot ID covers both
lists of descriptors, deck names and market. Publish the entire snapshot
in one transaction, replacing previous deck and history rows as well as
inventory. A failed transfer leaves all three views on the previous version.

### Optional offline previews

A desktop advertising `Sleeveleaf-Preview-Changes: 1` on the source response
accepts `POST /collection/v1/previews/changes` with `source` and `base` in
the v1 envelope. The version is the lowercase SHA-256 of the UTF-8 lines
`id:hash\n` for available owned previews in ascending ASCII ID order.
The response contains `source`, `version` and `changes`. Each changed ID maps
to its new digest or null for removal. An empty map means no change.
The desktop keeps two versions in memory. An unknown base or more than
4,096 changes returns a null map and the phone requests the index in pages.
The empty index is always a known base. Image availability is independent
of inventory revisions. The phone still checks local files and repairs
missing or corrupt JPEGs when the version matches.

For older peers or a full refresh the phone posts `{"source": …, "ids": […]}` inside the v1 envelope.
The server accepts up to 64 IDs within the 4096-byte control request limit.
Android sends 40 at a time. The reply body contains `source` and `hashes`,
a map from owned printing IDs to lowercase SHA-256 digests of the JPEG bytes.
The server uses the saved 360-pixel preview or the 160-pixel thumbnail.
Neither endpoint starts a download or serves the desktop original.

The image route checks the device grant, current ownership and requested
digest again. A missing or changed preview returns 404. Android limits each
file to 512 KiB and each dimension to 360 pixels, checks the digest and
decodes the JPEG before linking it. Cache files are keyed by content. Links
are scoped to the collection and restore generation. Sync checks for missing
previews even when the inventory snapshot is unchanged. Interrupted transfers
keep completed images. Android caps JPEGs and links at 256 MiB, removes
unowned links and unused files, and evicts least recently used images first.
Each shared JPEG counts once. Within a session, unchanged size and modification
time allow reuse after verification. Viewing an image still verifies its bytes.
The scanner, confirmed data and edit queue never
depend on the preview cache.

### Optional full-screen previews

When the source response advertises `Sleeveleaf-Zoom: 1`, Android can
request a larger preview after the gallery pass. The path hash identifies
the current **gallery** preview. The server verifies the grant, ownership
and gallery digest before deriving a JPEG from the local desktop cache.
It never fetches a missing file. The long edge must exceed 360 pixels and
is capped at 936 pixels. The encoded file must fit within 512 KiB.
An unavailable image or a stale digest returns 404.

The phone verifies the response against `Sleeveleaf-Zoom-SHA256` and checks
the JPEG dimensions before caching it. A larger preview belongs to the same
collection, generation, printing and gallery digest. Both sizes share the
256 MiB budget. Larger images are evicted first. Quick search and galleries
decode only small previews. The full-screen viewer uses the best available
local copy without requiring a network connection.

## Submit one change

[edits.json](../fixtures/collection-sync/edits.json) groups independent
request and reply examples. Each request carries the source, a fresh
`operation_id` UUID and a tagged `change`.

- `add` carries a manual card with name, actual language, finish and
  quantity. Omit unknown set code, set name and collector number. Use the
  existing desktop manual entry rules. The receipt returns the saved key.
- `set_quantity` carries an exact key, expected revision and desired
  absolute count from 1 to 1,000,000.
- `remove` carries the key and expected revision. Confirm deletion before
  submitting it. Never send a gallery grouping ID as the target.

Check authorization, collection and generation first. Within that scope
look up the operation receipt **before** checking the revision. Compare
the original typed request, independent of JSON formatting. Commit the
write and receipt together. Save conflicts and rejections in the same
scope too. A retry returns the original outcome even if inventory has
changed since then. Echo the operation ID in every reply.

| Example | Outcome |
| --- | --- |
| `increase`, `retry` | Same request and same applied receipt. No second increase or Activity entry, even if the reply was lost. |
| `reused_id` | Reject a different change with the same operation ID. |
| `stale_delete` | Conflict returns the current position. The two copies became three. Keep all three pending review. |
| `missing` | Conflict with a null current position. Never recreate the card automatically. |
| `restored` | Return the new source, fetch a fresh baseline and review old edits before submitting any replacement. |
| `removed` | An applied deletion returns the exact key, zero quantity and a null revision. |
| `manual` | Replace the temporary ID with the saved key on acknowledgement. |

Reject wrong collections and invalid edits with stable reason codes.
Keep unrelated changes moving. Retry an unconfirmed delivery with the
same ID and payload. A reviewed replacement gets a new ID and current
revision. Fetch a fresh manifest after writes. Use the refreshed snapshot
for conflict review because the original reply may describe an older state.

## Android repository

[ConfirmedCollectionRepository](../android/app/src/main/kotlin/io/sleeveleaf/collection/CollectionRepository.kt)
reads the last successfully imported snapshot from app-private SQLite. A
transfer writes to an inactive slot. The final transaction switches the slot
and records the last successful sync time, including for an empty snapshot.
An interrupted transfer leaves the prior snapshot readable and discards its
staged rows on the next import.

Gallery queries page by group, language and finish. A case-insensitive
substring can match a name, alias, collector number or location. A matching
gallery row returns all of its exact positions, and details can look up
either the group or a single inventory key. Apply combined metadata filters
to the same position, then sort and page using the entire matching variant.
The gallery and details use the same position for the title and artwork,
preferring an exact language match. Name and year sorting use that position.
Quantities and the latest addition date still cover all copies in the tile.
When names, years or quantities tie, Collection keeps the most recently
added variant first, even with a set filter. An album keeps collector
number order for ties.
Scrolling keeps the loaded rows and reads the next page by offset. A local
edit or a new snapshot refreshes the loaded range in one query.

The edit queue lives in the same private database, separate from the two
snapshot slots and the scanner outbox. Gallery queries overlay local changes
before filtering and paging. The Sync screen keeps pending removals visible.
Only the active collection displays pending edits and can start sending new
ones. When switching back to a collection, retry unacknowledged requests
for the verified collection ID and generation before downloading its snapshot.
Store the replies without changing the visible collection. This prevents a
committed addition from appearing twice after a lost reply.
Local additions and quantity increases sort after dated copies in chronological
order and first in **Recently added**. A local sequence preserves their order
across restarts and retries. The desktop supplies the confirmed dates after sync.

Manual additions with a known set and collector number share a tile with
copies in the same language and finish. For grouping and filtering, Android
trims the language label, applies Unicode NFKC and lowercases it as on desktop.
The original request stays intact for retries. The active snapshot supplies
the set name, year and size even if local edits hide the last confirmed copy.
An exact match on set and collector number also preserves the universe and
effective factions across languages and finishes. A new number inherits
neither field and needs desktop confirmation to count toward completion.
Snapshots without `gallery_v1` keep their saved set progress until the next sync.
Each addition keeps its temporary edit key, so cancelling it leaves the
other copies intact. Without a set or number, each addition stays separate
until the desktop resolves it.

When a snapshot refreshes a printing without changing the position's
revision, the phone displays the new metadata with the pending quantity.
This keeps search, filters and completion current without changing the
operation ID or the request awaiting delivery.

Before sending, repeated edits collapse to one desired quantity. After the
first send, the original request is immutable. A further change stores a
separate desired count. If the reply is lost, the phone retries the frozen
request. Once it records the reply, it can retry just the download. Publishing
the snapshot and settling accepted edits share a transaction, including
when the snapshot ID is unchanged.

A later change gets a new operation ID and the revision returned by the
receipt. If a manual addition merged with existing copies, its follow-up
adjusts only the number added on the phone. An earlier settled edit to the
same position does not block this adjustment. A newer revision or a restored
generation requires review. A missing position cannot be recreated through
quantity controls. The desktop stores operation receipts locally and clears
them when rotating the generation on restore.

Run `cargo test --locked --test collection_sync` from the repository root
and `./gradlew testDebugUnitTest --tests '*CollectionProtocolTest'` from
`android/`. The shared fixtures are also available to the Android test APK.
Run `./gradlew connectedDebugAndroidTest` on AgentPhone for the SQLite import
and reopen scenarios, including an enforced SQLite space limit. If a chunk
changes, refresh its byte count, SHA-256 and position count in the manifest.
