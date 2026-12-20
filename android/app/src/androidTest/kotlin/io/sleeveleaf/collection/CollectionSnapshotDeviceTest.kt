package io.sleeveleaf.collection

import android.database.sqlite.SQLiteFullException
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.IOException
import java.security.MessageDigest
import java.util.UUID
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CollectionSnapshotDeviceTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val filename = "collection-test-${UUID.randomUUID()}.db"
    private val manifest = fixture("manifest")
    private val source = Json.decodeFromString<Message<Manifest>>(manifest.decodeToString()).body.source
    private val chunks = listOf(fixture("chunk-0"), fixture("chunk-1"))

    @Test fun scopedDatabaseClosesItsConnection() {
        try {
            val connection = CollectionSnapshotDatabase(context, filename).use { it.writableDatabase }
            assertFalse(connection.isOpen)
        } finally {
            context.deleteDatabase(filename)
        }
    }

    @Test fun combinedGalleryFiltersAndProgressIncludePendingEditsOffline() {
        withDatabase { _, repository ->
            repository.install(source, manifest, chunks.asFlow())
            val garden = repository.albumOptions("grd").first()
            assertEquals(1, garden.unique)
            assertEquals(4L, garden.copies)
            assertEquals(2L, garden.foils)
            assertEquals(0.1, checkNotNull(garden.albums.single().completion), 0.0001)
            val filters = mapOf(
                Facet.COLOR to "blue",
                Facet.TYPE to "artifact",
                Facet.RARITY to "rare",
                Facet.FACTION to "Sailmakers",
                Facet.YEAR to "2025",
                Facet.UNIVERSE to "magic",
                Facet.ARTIST to "a. finch"
            )
            val combined = GalleryQuery("Binder", "grd", "de", true, filters)
            val tiles = repository.gallery(combined, 0, 10).first()
            assertEquals(listOf(Finish.FOIL, Finish.ETCHED), tiles.map { it.variant.finish })
            for (facet in filters.keys) {
                val wrong = combined.copy(filters = filters + (facet to "no match"))
                assertTrue(repository.gallery(wrong, 0, 10).first().isEmpty())
            }
            assertEquals(garden, repository.albumOptions("grd").first())
            val etched = tiles.last().positions.single()
            repository.enqueue(Edit(source, UUID.randomUUID(), etched.changeTo(0)))
            val updated = repository.albumOptions("grd").first()
            assertEquals(3L, updated.copies)
            assertEquals(1L, updated.foils)
            assertEquals(garden.albums, updated.albums)
            assertEquals(Finish.FOIL, repository.gallery(combined, 0, 10).first().single().variant.finish)
        }
    }

    @Test fun scrollingAndLocalChangesKeepAllLoadedPagesInOrder() {
        withDatabase { _, repository ->
            repository.install(source, manifest, chunks.asFlow())
            val limits = MutableStateFlow(2)
            val results = Channel<List<GalleryRow>>()
            val query = GalleryQuery(order = CardOrder.NAME)
            withTimeout(10_000) {
                launch { repository.pagedGallery(query, limits).take(4).collect { results.send(it) } }
                val all = repository.gallery(query, 0, 10).first()
                assertEquals(all.take(2), results.receive())
                limits.value = 4
                assertEquals(all.take(4), results.receive())
                val target = all.first { it.positions.size == 1 }.positions.single()
                repository.enqueue(Edit(source, UUID.randomUUID(), target.changeTo(0)))
                val remaining = all.filterNot { target in it.positions }
                assertEquals(remaining.take(4), results.receive())
                limits.value = 6
                assertEquals(remaining, results.receive())
            }
        }
    }

    @Test fun matchingVariantUsesAllItsPositionsForQuantityPagingAndDetails() {
        withDatabase { _, repository ->
            val card = Json.decodeFromString<List<Position>>(chunks.first().decodeToString()).first()
            val manual = card.copy(
                key = card.key.copy(printingId = "manual"),
                quantity = 4,
                gallery = null,
                location = "New binder"
            )
            val other = card.copy(key = card.key.copy(printingId = "other"), groupId = "g2", quantity = 3)
            val (header, bytes) = snapshot("grouped", listOf(listOf(card, manual, other)))
            repository.install(source, header, bytes.asFlow())
            val query = GalleryQuery(filters = mapOf(Facet.RARITY to "rare"), order = CardOrder.MOST)
            val tile = repository.gallery(query, 0, 1).first().single()
            assertEquals(6, tile.positions.sumOf { it.quantity })
            assertEquals(tile, repository.details(tile.variant).first())
            assertEquals(other, repository.gallery(query, 1, 1).first().single().positions.single())
            assertEquals(tile, repository.gallery(query.copy(search = "New binder"), 0, 1).first().single())
            repository.enqueue(Edit(source, UUID.randomUUID(), manual.changeTo(0)))
            assertEquals(other, repository.gallery(query, 0, 1).first().single().positions.single())
        }
    }

    @Test fun nameAndYearPagingUseTheExactLanguageShownInTheGalleryAndDetails() {
        withDatabase { _, repository ->
            val card = Json.decodeFromString<List<Position>>(chunks.first().decodeToString()).first()
            val exact = card.copy(printedName = "Zulu", releaseYear = 2000, lastAddedAt = null)
            val reference = card.copy(
                key = card.key.copy(printingId = "a-reference"),
                name = "Alpha",
                referenceArt = true,
                releaseYear = 2025
            )
            val other = card.copy(
                key = card.key.copy(printingId = "b-other"),
                groupId = "other",
                collectorNumber = "8",
                name = "Beta",
                releaseYear = 2010,
                lastAddedAt = 1
            )
            val (header, bytes) = snapshot("representative", listOf(listOf(reference, other, exact)))
            repository.install(source, header, bytes.asFlow())
            suspend fun page(order: CardOrder, offset: Int) =
                repository.gallery(GalleryQuery(order = order), offset, 1).first().single()

            val tile = page(CardOrder.NAME, 1)
            assertEquals(other, page(CardOrder.NAME, 0).positions.single())
            assertEquals(listOf(exact, reference), tile.positions)
            assertEquals(tile, repository.details(tile.variant).first())
            assertEquals(tile, page(CardOrder.YEAR_ASC, 0))
            assertEquals(tile, page(CardOrder.YEAR_DESC, 1))
            assertEquals(tile, page(CardOrder.RECENT, 0))
            assertEquals(tile, page(CardOrder.MOST, 0))
            repository.enqueue(Edit(source, UUID.randomUUID(), exact.changeTo(0)))
            assertEquals(reference, page(CardOrder.NAME, 0).positions.single())
        }
    }

    @Test fun collectionTiesKeepRecencyEvenWithASetFilterWhileAlbumTiesKeepNumberOrder() {
        withDatabase { _, repository ->
            val card = Json.decodeFromString<List<Position>>(chunks.first().decodeToString()).first()
            fun row(code: String, number: String, added: Long?) = card.copy(
                groupId = "$code-$number",
                key = card.key.copy(printingId = "$code-$number"),
                set = code,
                collectorNumber = number,
                lastAddedAt = added
            )
            val older = row("abc", "1", 1)
            val first = row("grd", "2", 2)
            val last = row("grd", "10", 3)
            val unknown = row("abc", "3", null)
            val (header, bytes) = snapshot("ties", listOf(listOf(older, first, last, unknown)))
            repository.install(source, header, bytes.asFlow())
            suspend fun rows(query: GalleryQuery, offset: Int = 0, limit: Int = 10) =
                repository.gallery(query, offset, limit).first().map { it.positions.single() }
            val orders = listOf(
                CardOrder.NAME,
                CardOrder.YEAR_ASC,
                CardOrder.YEAR_DESC,
                CardOrder.MOST,
                CardOrder.FEWEST
            )
            for (order in orders) {
                val query = GalleryQuery(order = order)
                assertEquals(listOf(last, first, older, unknown), rows(query))
                assertEquals(listOf(first, older), rows(query, 1, 2))
                assertEquals(listOf(last, first), rows(query.copy(set = "grd")))
                assertEquals(listOf(first, last), rows(query.copy(album = "grd")))
            }
            repository.adjust(source, older, 1)
            assertEquals(older.key, rows(GalleryQuery(order = CardOrder.NAME)).first().key)
        }
    }

    @Test fun mixedSetOpensInNumberOrderAndMissingDatesStayLast() {
        withDatabase { _, repository ->
            val card = Json.decodeFromString<List<Position>>(chunks.first().decodeToString()).first()
            fun row(number: String, year: Int?, added: Long?, quantity: Int, name: String) = card.copy(
                groupId = number,
                key = card.key.copy(printingId = number),
                name = name,
                collectorNumber = number,
                releaseYear = year,
                lastAddedAt = added,
                quantity = quantity,
                gallery = checkNotNull(card.gallery).copy(universe = if (number == "10") "godzilla" else "magic")
            )
            val mixed = listOf(
                row("10", 2021, 2000, 1, "Ash"),
                row("7a", null, 3000, 3, "Oak"),
                row("7", 2023, null, 2, "Pine")
            )
            val (header, bytes) = snapshot("mixed", listOf(mixed))
            repository.install(source, header, bytes.asFlow())
            val set = repository.galleryOptions.first().albums.browse("", "crossovers", SetOrder.NAME).single()
            assertEquals(3, set.owned)
            suspend fun numbers(order: CardOrder): List<String> {
                val query = GalleryQuery(set = set.code, order = order)
                return repository.gallery(query, 0, 10).first().map { it.variant.groupId }
            }
            assertEquals(listOf("7", "7a", "10"), numbers(CardOrder.NUMBER))
            assertEquals(listOf("7a", "10", "7"), numbers(CardOrder.RECENT))
            assertEquals(listOf("10", "7a", "7"), numbers(CardOrder.OLDEST))
            assertEquals(listOf("7", "10", "7a"), numbers(CardOrder.YEAR_DESC))
            assertEquals(listOf("10", "7", "7a"), numbers(CardOrder.YEAR_ASC))
            assertEquals(listOf("7a", "7", "10"), numbers(CardOrder.MOST))
            assertEquals(listOf("10", "7", "7a"), numbers(CardOrder.FEWEST))
            assertEquals(listOf("10", "7a", "7"), numbers(CardOrder.NAME))
        }
    }

    @Test fun pagedVariantsAndExactPositionsRemainAvailableAfterReopening() {
        withDatabase { database, repository ->
            repository.install(source, manifest, chunks.asFlow())
            database.close()
            CollectionSnapshotDatabase(context, filename).use { reopened ->
                val offline = SqliteCollectionRepository(reopened)
                assertEquals(source, offline.confirmed.first()?.source)
                val all = offline.gallery(GalleryQuery(), 0, 20).first()
                assertEquals(6, all.size)
                assertEquals(7, all.sumOf { it.positions.size })
                assertEquals(all.take(2), offline.gallery(GalleryQuery(), 0, 2).first())
                assertEquals(all.drop(2), offline.gallery(GalleryQuery(), 2, 20).first())
                val river = offline.gallery(GalleryQuery(search = "7A", set = "rvr"), 0, 20).first().single()
                assertEquals("ancient greek", river.variant.language)
                assertEquals(setOf("river-de", "river-en"), river.positions.map { it.key.printingId }.toSet())
                assertTrue(river.positions.all { it.collectorNumber == "7a" && it.referenceArt })
                assertTrue(
                    river.positions.all { it.setSize == null && it.releaseYear == null && it.lastAddedAt == null }
                )
                assertEquals(river, offline.details(river.variant).first())
                val exact = river.positions.first()
                assertEquals(exact, offline.position(exact.key).first())
                val manual = all.filter { row -> row.positions.all { it.set == null && it.collectorNumber == null } }
                assertEquals(2, manual.size)
                assertNotEquals(manual[0].variant, manual[1].variant)
                assertTrue(manual.all { it.positions.size == 1 })

                val combined = GalleryQuery(search = "PAPIERSEGEL", set = "GRD", language = "de", foilsOnly = true)
                val foils = offline.gallery(combined, 0, 20).first()
                assertEquals(setOf(Finish.FOIL, Finish.ETCHED), foils.map { it.variant.finish }.toSet())
                assertEquals(
                    Finish.ETCHED,
                    offline.gallery(combined.copy(search = "binder c"), 0, 20).first().single().variant.finish
                )
            }
        }
    }

    @Test fun interruptedAndCorruptTransfersLeaveLastSuccessfulSnapshotThenEmptyReplacesIt() {
        withDatabase { database, repository ->
            repository.install(source, manifest, chunks.asFlow())
            val baseline = repository.confirmed.first()
            val rows = repository.gallery(GalleryQuery(), 0, 20).first()
            val original = rows.first().positions
            val changed = listOf(original.first().copy(quantity = 3, location = "New location")) + original.drop(1)
            val (update, raw) = snapshot("update", listOf(changed, rows.last().positions))
            val interrupted = flow {
                emit(raw.first())
                assertEquals(baseline, repository.confirmed.first())
                assertEquals(rows, repository.gallery(GalleryQuery(), 0, 20).first())
                throw IOException("Transfer interrupted")
            }
            assertThrows(IOException::class.java) {
                runBlocking { repository.install(source, update, interrupted) }
            }
            database.close()
            CollectionSnapshotDatabase(context, filename).use { reopened ->
                val offline = SqliteCollectionRepository(reopened)
                assertEquals(baseline, offline.confirmed.first())
                assertEquals(rows, offline.gallery(GalleryQuery(), 0, 20).first())
                assertThrows(IllegalArgumentException::class.java) {
                    runBlocking {
                        val corrupt = raw.last().copyOf().apply { set(lastIndex, 0) }
                        offline.install(source, update, flowOf(raw.first(), corrupt))
                    }
                }
                assertEquals(baseline, offline.confirmed.first())
                assertEquals(rows, offline.gallery(GalleryQuery(), 0, 20).first())

                offline.install(source, update, raw.asFlow())
                assertEquals("update", offline.confirmed.first()?.snapshotId)
                val newRows = offline.gallery(GalleryQuery(search = "new location"), 0, 20).first()
                assertEquals(changed, newRows.single().positions)

                val (empty, _) = snapshot("empty", emptyList())
                offline.install(source, empty, flowOf())
                assertEquals("empty", offline.confirmed.first()?.snapshotId)
                assertTrue(offline.gallery(GalleryQuery(), 0, 20).first().isEmpty())
                assertNull(offline.details(rows.first().variant).first())
                assertNull(offline.position(rows.first().positions.first().key).first())
            }
        }
    }

    @Test fun unsupportedFormatAndWrongSourceNeverReplaceTheConfirmedCollection() {
        withDatabase { _, repository ->
            repository.install(source, manifest, chunks.asFlow())
            val baseline = repository.confirmed.first()
            val future = manifest.decodeToString().replace("sleeveleaf.collection/1", "sleeveleaf.collection/2")
            for ((expected, candidate) in listOf(
                source to future.encodeToByteArray(),
                source.copy(collectionId = UUID.randomUUID()) to manifest,
                source.copy(generation = UUID.randomUUID()) to manifest
            )) {
                assertThrows(IllegalArgumentException::class.java) {
                    runBlocking { repository.install(expected, candidate, flow { error("Read an untrusted chunk") }) }
                }
                assertEquals(baseline, repository.confirmed.first())
            }
        }
    }

    @Test fun onlyTheActiveSnapshotCanRecordAnUnchangedSync() {
        withDatabase { _, repository ->
            repository.install(source, manifest, chunks.asFlow())
            val before = checkNotNull(repository.confirmed.first())
            val rows = repository.gallery(GalleryQuery(), 0, 20).first()
            val options = repository.galleryOptions.first()
            assertEquals(listOf("grd", "rvr"), options.sets)
            assertTrue(options.languages.containsAll(listOf("de", "en", "ancient greek")))
            val binder = repository.gallery(GalleryQuery(search = "Binder B"), 0, 20).first().single()
            assertEquals(Finish.FOIL, binder.variant.finish)
            assertEquals("de", binder.variant.language)
            assertTrue(!repository.markSynced(source.copy(generation = UUID.randomUUID()), before.snapshotId))
            assertEquals(before, repository.confirmed.first())
            assertTrue(repository.markSynced(source, before.snapshotId))
            assertEquals(rows, repository.gallery(GalleryQuery(), 0, 20).first())
            assertTrue(checkNotNull(repository.confirmed.first()).syncedAtMillis >= before.syncedAtMillis)
        }
    }

    @Test fun greekSigmaMatchesInNewAndUpgradedSearchIndexes() {
        withDatabase { database, repository ->
            val original = Json.decodeFromString<List<Position>>(chunks.first().decodeToString()).first()
            val greek = original.copy(printedName = "ΟΣΙΡΙΣ", location = "ΑΣΤΕΡΙ")
            val (miniManifest, raw) = snapshot("greek", listOf(listOf(greek)))
            repository.install(source, miniManifest, raw.asFlow())
            val before = repository.confirmed.first()
            val searches = listOf("ΟΣ", "ος", "οσ", "Ας")
            for (search in searches) {
                val match = repository.gallery(GalleryQuery(search = search), 0, 20).first().single()
                assertEquals(listOf(greek), match.positions)
            }

            // Version 1 has the same schema and stores lowercase rather than folded text.
            database.writableDatabase.apply {
                execSQL("UPDATE collection_position SET search_text = ?", arrayOf("ΟΣΙΡΙΣ\u001fΑΣΤΕΡΙ".lowercase()))
                version = 1
            }
            database.close()

            CollectionSnapshotDatabase(context, filename).use { reopened ->
                val offline = SqliteCollectionRepository(reopened)
                assertEquals(before, offline.confirmed.first())
                for (search in searches) {
                    val match = offline.gallery(GalleryQuery(search = search), 0, 20).first().single()
                    assertEquals(listOf(greek), match.positions)
                }
            }
        }
    }

    @Test fun sqliteOutOfSpaceDuringStagingLeavesThePreviousCollectionReadable() {
        withDatabase { database, repository ->
            repository.install(source, manifest, chunks.asFlow())
            val baseline = repository.confirmed.first()
            val rows = repository.gallery(GalleryQuery(), 0, 20).first()
            val original = rows.first().positions.first()
            val largeChunk = List(40) { index ->
                original.copy(
                    key = original.key.copy(printingId = "large-$index"),
                    searchNames = listOf("Long searchable alias ".repeat(600))
                )
            }
            val (update, raw) = snapshot("large", listOf(largeChunk))
            val db = database.writableDatabase
            val allocated = db.rawQuery("PRAGMA page_count", null).use {
                check(it.moveToFirst())
                it.getLong(0) * db.pageSize
            }
            assertEquals(allocated, db.setMaximumSize(allocated))
            assertThrows(SQLiteFullException::class.java) {
                runBlocking { repository.install(source, update, raw.asFlow()) }
            }
            assertEquals(baseline, repository.confirmed.first())
            assertEquals(rows, repository.gallery(GalleryQuery(), 0, 20).first())
            database.close()
            CollectionSnapshotDatabase(context, filename).use { reopened ->
                val offline = SqliteCollectionRepository(reopened)
                assertEquals(baseline, offline.confirmed.first())
                assertEquals(rows, offline.gallery(GalleryQuery(), 0, 20).first())
            }
        }
    }

    @Test fun failedRowReadsStillCloseTheCursor() {
        withDatabase { db, _ ->
            lateinit var cursor: android.database.Cursor
            assertThrows(IOException::class.java) {
                db.readableDatabase.withRows("SELECT 1", null) {
                    cursor = it
                    throw IOException("interrupted read")
                }
            }
            assertTrue(cursor.isClosed)
        }
    }

    @Test fun largeOfflineCollectionsSupportColdAndRepeatedReads() {
        withDatabase { _, repo ->
            val base = Json.decodeFromString<List<Position>>(chunks.first().decodeToString()).first().copy(
                details = CardDetails(
                    faces = listOf(Face(types = listOf("creature"), power = "2", toughness = "3")),
                    rules = listOf(Rule("Synthetic card text. ".repeat(6))),
                    mana = 2.0
                )
            )
            for (size in listOf(5000, 25000)) {
                val parts = List(size / 250) { page ->
                    val rows = List(250) { row ->
                        val id = page * 250 + row
                        base.copy(
                            key = base.key.copy(printingId = "id$id"),
                            groupId = "g$id",
                            name = "Test card $id",
                            collectorNumber = id.toString(),
                            setSize = size
                        )
                    }
                    Json.encodeToString(rows).encodeToByteArray()
                }
                val descriptors = parts.map {
                    Chunk(it.size, 250, MessageDigest.getInstance("SHA-256").digest(it).toHexString())
                }
                val library = Library(emptyMap(), "cardmarket", emptyList())
                val data = Manifest(source, "large-$size", size, descriptors, library)
                val header = Json.encodeToString(Message(Protocol.V1, data)).encodeToByteArray()
                repo.install(source, header, parts.asFlow())
                // Report timings without making correctness depend on runner speed.
                suspend fun measure(label: String, read: suspend () -> Unit) {
                    val times = List(3) {
                        val start = System.nanoTime()
                        read()
                        (System.nanoTime() - start) / 1000
                    }
                    Log.i("SleeveleafPerf", "$size positions, $label (cold then warm, microseconds) $times")
                }
                measure("first page") { assertEquals(51, repo.gallery(GalleryQuery(), 0, 51).first().size) }
                measure("navigation") { assertEquals(size, repo.navigation.first().size) }
                val index = repo.navigation.first()
                measure("search") {
                    val hits = navigate("test card 42", index, emptyList(), emptyMap(), emptyMap(), QUICK_PAGE)
                    assertEquals("g42", hits.first().card?.variant?.groupId)
                }
                measure("summary") { assertEquals(size, repo.galleryOptions.first().unique) }
            }
        }
    }

    @Test fun collectionLargerThanScannerLimitSurvivesAnOfflineRestart() {
        withDatabase { database, repository ->
            val card = Json.decodeFromString<List<Position>>(chunks.first().decodeToString()).first()
            val alias = "Synthetic alias ".repeat(512)
            val pages = List(9) { page ->
                List(90) { row ->
                    val id = "test-$page-$row"
                    card.copy(key = card.key.copy(printingId = id), groupId = id, searchNames = listOf(alias))
                }
            }
            val (header, bytes) = snapshot("oversize", pages)
            assertTrue(bytes.sumOf { it.size } > 6 * 1024 * 1024)
            repository.install(source, header, bytes.asFlow())
            database.close()
            CollectionSnapshotDatabase(context, filename).use { reopened ->
                val offline = SqliteCollectionRepository(reopened)
                assertEquals(810, offline.previewIds().size)
                assertEquals(pages.last().last(), offline.position(pages.last().last().key).first())
            }
        }
    }

    @Test fun libraryFiltersSameFaceAndPricesAndDecksSurviveRestart() {
        withDatabase { db, repo ->
            val deck = UUID.randomUUID().toString()
            val empty = UUID.randomUUID().toString()
            val decks = mapOf(deck to "Sails", empty to "Empty")
            val split = Json.decodeFromString<CardDetails>(fixture("split-details").decodeToString())
            val garden = Json.decodeFromString<List<Position>>(chunks.first().decodeToString())
            val base = garden.first().copy(
                inDeck = true,
                details = split.copy(decks = listOf(deck), quote = Quote(105, "2024-01-01", "cardmarket", "EUR"))
            )
            val foil = garden[1].copy(
                inDeck = true,
                details = CardDetails(decks = listOf(deck), quote = Quote(218, "2024-01-01", "cardmarket", "EUR"))
            )
            val etched = garden[2].copy(inDeck = false, details = CardDetails())
            val outside = base.copy(
                key = base.key.copy(printingId = "other"),
                inDeck = false,
                details = CardDetails()
            )
            val library = Library(decks, "cardmarket", emptyList())
            val (header, bytes) = snapshot("library", listOf(listOf(base, foil, etched, outside)), library)
            repo.install(source, header, bytes.asFlow())
            val query = GalleryQuery(
                search = "sail",
                filters = mapOf(Facet.TYPE to "creature"),
                deck = deck,
                properties = Properties(
                    "draw  TWO",
                    "Kite",
                    "Sailing",
                    Bounds("2.5", "2.5"),
                    Bounds(variable = true),
                    Bounds("2", "2")
                )
            )
            suspend fun found(properties: Properties) = repo.gallery(query.copy(properties = properties), 0, 10).first()
            assertEquals(listOf(base), found(query.properties).single().positions)
            assertTrue(found(query.properties.copy(toughness = Bounds("3"))).isEmpty())
            assertTrue(found(query.properties.copy(subtype = "Boat")).isEmpty())
            assertTrue(found(Properties(rules = "{X} Then")).isEmpty())
            assertEquals(1, found(Properties(rules = "two cards")).size)
            val summary = repo.deckOptions(deck).first()
            assertEquals(0L, repo.deckOptions(empty).first().copies)
            assertEquals(3L, summary.copies)
            assertEquals(428.toBigInteger(), summary.estimate?.cents)
            assertEquals(3L, repo.galleryOptions.first().estimate?.priced)
            assertEquals(6L, repo.galleryOptions.first().estimate?.total)
            suspend fun order(sort: CardOrder) =
                repo.gallery(GalleryQuery(order = sort), 0, 10).first().map { it.variant.finish }
            assertEquals(listOf(Finish.FOIL, Finish.NONFOIL, Finish.ETCHED), order(CardOrder.PRICE_DESC))
            assertEquals(listOf(Finish.NONFOIL, Finish.FOIL, Finish.ETCHED), order(CardOrder.PRICE_ASC))

            val usd = base.copy(
                details = split.copy(decks = listOf(deck), quote = Quote(10, "2024", "scryfall", "USD"))
            )
            val (changed, data) = snapshot("usd", listOf(listOf(usd, etched)), library.copy(market = "scryfall"))
            repo.install(source, changed, data.asFlow())
            db.close()
            CollectionSnapshotDatabase(context, filename).use { reopened ->
                val offline = SqliteCollectionRepository(reopened)
                assertEquals(decks, offline.decks.first())
                val estimate = checkNotNull(offline.galleryOptions.first().estimate)
                assertEquals("USD", estimate.quote.currency)
                assertEquals(20.toBigInteger(), estimate.cents)
                assertEquals(3L, estimate.total)
                assertEquals(2L, estimate.priced)
                assertEquals(1, offline.gallery(query, 0, 10).first().size)
            }
        }
    }

    @Test fun historyPublishesAtomicallyEvenWithNoRemainingCards() {
        withDatabase { db, repo ->
            repo.install(source, manifest, chunks.asFlow())
            val batch = ActivityRecord(
                5,
                "2024-01-02",
                true,
                1,
                BatchCounts(
                    3, 3, 1, 0, 0, 0, 0, 3, 0, 0, mapOf("de" to 3), mapOf("creature" to 3),
                    mapOf("rare" to 3), emptyMap()
                )
            )
            val history = Json.encodeToString(listOf(batch)).encodeToByteArray()
            val descriptor = Chunk(history.size, 1, MessageDigest.getInstance("SHA-256").digest(history).toHexString())
            val library = Library(emptyMap(), "cardmarket", listOf(descriptor))
            val (raw, _) = snapshot("undone", emptyList(), library)
            assertThrows(IllegalArgumentException::class.java) {
                runBlocking { repo.install(source, raw, flowOf(ByteArray(history.size))) }
            }
            assertEquals(8L, repo.galleryOptions.first().copies)
            repeat(2) { repo.install(source, raw, flowOf(history)) }
            db.close()
            CollectionSnapshotDatabase(context, filename).use { reopened ->
                val offline = SqliteCollectionRepository(reopened)
                assertEquals(0L, offline.galleryOptions.first().copies)
                assertEquals(batch, offline.activity(10).first().single())
                val counts = batch.counts.breakdown()
                assertEquals(mapOf("multicolor" to 3L), counts[Facet.COLOR])
                assertEquals(mapOf("de" to 3L), counts[Facet.LANGUAGE])
            }
        }
    }

    private fun fixture(name: String): ByteArray = instrumentation.context.assets.open("$name.json").use {
        it.readBytes()
    }

    private fun snapshot(
        id: String,
        positions: List<List<Position>>,
        library: Library? = null
    ): Pair<ByteArray, List<ByteArray>> {
        val raw = positions.map { Json.encodeToString(it).encodeToByteArray() }
        val manifest = Manifest(
            source,
            id,
            positions.sumOf { it.size },
            raw.zip(positions) { bytes, rows ->
                Chunk(bytes.size, rows.size, MessageDigest.getInstance("SHA-256").digest(bytes).toHexString())
            },
            library
        )
        return Json.encodeToString(Message(Protocol.V1, manifest)).encodeToByteArray() to raw
    }

    private fun withDatabase(block: suspend (CollectionSnapshotDatabase, SqliteCollectionRepository) -> Unit) {
        try {
            runBlocking {
                CollectionSnapshotDatabase(context, filename).use { database ->
                    block(database, SqliteCollectionRepository(database))
                }
            }
        } finally {
            context.deleteDatabase(filename)
        }
    }
}
