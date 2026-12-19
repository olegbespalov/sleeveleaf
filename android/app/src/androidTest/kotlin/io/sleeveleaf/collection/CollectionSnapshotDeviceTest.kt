package io.sleeveleaf.collection

import android.database.sqlite.SQLiteFullException
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.IOException
import java.security.MessageDigest
import java.util.UUID
import kotlinx.coroutines.flow.asFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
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

    private fun fixture(name: String): ByteArray = instrumentation.context.assets.open("$name.json").use {
        it.readBytes()
    }

    private fun snapshot(id: String, positions: List<List<Position>>): Pair<ByteArray, List<ByteArray>> {
        val raw = positions.map { Json.encodeToString(it).encodeToByteArray() }
        val manifest = Manifest(
            source,
            id,
            positions.sumOf { it.size },
            raw.zip(positions) { bytes, rows ->
                Chunk(bytes.size, rows.size, MessageDigest.getInstance("SHA-256").digest(bytes).toHexString())
            }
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
