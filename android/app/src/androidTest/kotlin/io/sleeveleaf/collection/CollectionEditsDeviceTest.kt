package io.sleeveleaf.collection

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import java.util.UUID
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CollectionEditsDeviceTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val filename = "offline-${UUID.randomUUID()}.db"
    private var db = CollectionSnapshotDatabase(context, filename)
    private var repository = SqliteCollectionRepository(db)
    private val source = Source(UUID.randomUUID(), UUID.randomUUID())
    private val desktop = Desktop(source)
    private val client = CollectionPairingClient { desktop }
    private val cards = listOf("chunk-0", "chunk-1").flatMap { name ->
        instrumentation.context.assets.open("$name.json").bufferedReader().use {
            Json.decodeFromString<List<Position>>(it.readText())
        }
    }
    private val foil = cards.single { it.location == "Binder B" }
    private val english = cards.single { it.location == "Box A" }

    @Test fun readOnlySyncDoesNotDoubleCountAManualAdditionAfterALostReply() = runBlocking {
        desktop.publish(listOf(english))
        sync()
        val add = edit(Change.Add(ManualCard("Folded Kite", "en", Finish.NONFOIL, 1)))
        repository.enqueue(add)
        desktop.reply = { throw IOException("reply lost") }
        assertThrows(IOException::class.java) { runBlocking { sync() } }
        reopen()

        // The desktop committed the addition, but cannot replay the receipt on this connection.
        val saved = english.copy(
            name = "Folded Kite",
            groupId = "manualKite",
            key = english.key.copy(printingId = "manualKite"),
            quantity = 1,
            set = null,
            collectorNumber = null
        )
        desktop.publish(listOf(english, saved))
        desktop.supportsEdits = false
        val before = repository.confirmed.first()
        assertTrue(sync().deferred)
        assertEquals(before, repository.confirmed.first())
        assertEquals(add, repository.pending.first().single().edit)
        val matches = repository.gallery(GalleryQuery(search = "Folded Kite"), 0, 10).first()
        val displayed = matches.flatMap { it.positions }.sumOf { it.quantity }

        desktop.supportsEdits = true
        desktop.reply = { Outcome.Applied(saved.key, saved.quantity, saved.revision) }
        sync()
        assertTrue(repository.pending.first().isEmpty())
        assertEquals(english.quantity.toLong() + 1, repository.galleryOptions.first().copies)
        assertEquals(1, displayed)
    }

    private fun reopen() {
        db.close()
        db = CollectionSnapshotDatabase(context, filename)
        repository = SqliteCollectionRepository(db)
    }

    @After fun close() {
        db.close()
        context.deleteDatabase(filename)
    }

    private fun edit(change: Change) = Edit(source, UUID.randomUUID(), change)

    private suspend fun sync(origin: Source = source): SyncResult {
        val pairing = SavedCollectionPairing(
            "https://192.168.10.2:8766",
            "a".repeat(64),
            Paired(UUID.randomUUID(), "b".repeat(64), origin)
        )
        return client.sync(pairing, repository)
    }

    @Test fun unchangedSyncReusesSearchAndSummaryButLocalChangesRefreshBoth() = runBlocking {
        desktop.publish(cards)
        sync()
        val search = repository.navigation.first()
        val summary = repository.galleryOptions.first()
        assertTrue(!sync().changed)
        assertSame(search, repository.navigation.first())
        assertSame(summary, repository.galleryOptions.first())
        repository.enqueue(edit(Change.Add(ManualCard("New Kite", "de", Finish.FOIL, 2))))
        assertTrue(repository.navigation.first().any { it.title == "New Kite" })
        assertEquals(summary.copies + 2, repository.galleryOptions.first().copies)
    }

    @Test fun savedSummaryTracksRemovalCancellationAndUpgradeAcrossRestarts() = runBlocking {
        desktop.publish(cards)
        sync()
        reopen()
        val expected = cards.asSequence().summarize()
        assertEquals(expected, repository.galleryOptions.first())
        val remove = edit(foil.changeTo(0))
        repository.enqueue(remove)
        db.writableDatabase.version = 11
        reopen()
        val visible = cards.filterNot { it.key == foil.key }.asSequence().summarize()
        assertEquals(visible, repository.galleryOptions.first())
        repository.cancelUnsent(remove.operationId)
        reopen()
        assertEquals(expected, repository.galleryOptions.first())
    }

    @Test fun upgradingSearchRestoresLocalizedNamesAndUnsentCards() = runBlocking {
        desktop.publish(cards)
        sync()
        repository.enqueue(edit(Change.Add(ManualCard("New Kite", "de", Finish.FOIL, 2))))
        db.writableDatabase.apply {
            execSQL("UPDATE collection_position SET navigation = NULL")
            version = 10
        }
        reopen()
        val search = repository.navigation.first()
        assertTrue(search.any { it.title == "New Kite" })
        assertTrue(search.any { it.title == foil.printedName && normalized(foil.name) in it.names })
        assertEquals(1, repository.pending.first().size)
    }

    @Test fun scannerLookupUsesExactNumberAndShowsPendingInventoryAcrossVariants() = runBlocking {
        suspend fun copies(number: String = "7a") = repository.ownedAt("GRD", number).first()
        assertNull(copies())
        desktop.publish(cards)
        sync()
        assertTrue(checkNotNull(copies("007a")).isEmpty())
        assertEquals(4, checkNotNull(copies()).sumOf { it.quantity })
        assertEquals("Binder B", checkNotNull(copies()).single { it.key == foil.key }.location)
        repository.adjust(source, english, 1)
        repository.enqueue(edit(foil.changeTo(0)))
        val add = ManualCard("Kite", "ja", Finish.FOIL, 3, set = "grd", collectorNumber = "7a")
        repository.enqueue(edit(Change.Add(add)))
        repository.enqueue(edit(Change.Add(add.copy(collectorNumber = "007a", quantity = 5))))
        val owned = checkNotNull(copies())
        assertEquals(7, owned.sumOf { it.quantity })
        assertTrue(owned.none { it.key == foil.key })
        assertEquals(3, owned.single { it.key.language == "ja" }.quantity)
        assertEquals(5, checkNotNull(copies("007a")).single().quantity)
    }

    @Test fun manualCopiesJoinAnOwnedTileButCanBeEditedAndCancelledSeparately() = runBlocking {
        desktop.publish(cards)
        sync()
        val card = ManualCard("Paper Sail", "de", Finish.FOIL, 2, set = "GRD", collectorNumber = "7a")
        val first = edit(Change.Add(card))
        val second = edit(Change.Add(card.copy(quantity = 1)))
        repository.enqueue(first)
        repository.enqueue(second)
        reopen()

        val query = GalleryQuery(set = "grd", order = CardOrder.MOST)
        val tiles = repository.gallery(query, 0, 10).first()
        assertEquals(3, tiles.size)
        val combined = tiles.first()
        assertEquals(Variant(foil.groupId, "de", Finish.FOIL), combined.variant)
        assertEquals(4, combined.positions.sumOf { it.quantity })
        assertEquals(3, combined.positions.map { it.key }.distinct().size)
        assertEquals(combined, repository.details(combined.variant).first())
        val pending = combined.positions.single { it.quantity == 2 }
        repository.adjust(source, pending, 1)
        repository.cancelUnsent(second.operationId)
        val remaining = checkNotNull(repository.details(combined.variant).first())
        assertEquals(4, remaining.positions.sumOf { it.quantity })
        assertEquals(foil, repository.position(foil.key).first())
        repository.cancelUnsent(first.operationId)
        assertEquals(listOf(foil), repository.details(combined.variant).first()?.positions)
    }

    @Test fun quickSearchIncludesManualAliasesWithoutReplacingTheTilePreview() = runBlocking {
        desktop.publish(cards)
        sync()
        val card = ManualCard("Other printed title", "de", Finish.FOIL, 1, set = "GRD", collectorNumber = "7a")
        val addition = edit(Change.Add(card))
        repository.enqueue(addition)
        reopen()

        suspend fun find(name: String) =
            navigate(name, repository.navigation.first(), emptyList(), emptyMap(), emptyMap())
        val result = checkNotNull(find(card.name).single().card)
        assertEquals(foil.variant(), result.variant)
        assertEquals(foil.printedName, result.title)
        assertEquals(foil.key.printingId, result.printing)
        assertTrue(find(foil.name).any { it.card?.variant == result.variant })
        repository.cancelUnsent(addition.operationId)
        assertTrue(find(card.name).isEmpty())
    }

    @Test fun normalizedManualLanguageSharesCountsFiltersAndEditsAfterUpgrade() = runBlocking {
        desktop.publish(listOf(english))
        sync()
        val card = ManualCard("Sail", "ＥＮ", Finish.NONFOIL, 1, "grd", collectorNumber = "7a")
        val add = edit(Change.Add(card))
        repository.enqueue(add)
        assertEquals(add, repository.nextForDelivery(source))
        val query = GalleryQuery(language = "en")
        assertEquals(2, repository.gallery(query, 0, 10).first().single().positions.size)
        val queued = repository.pending.first().single().display()
        val old = queued.copy(key = queued.key.copy(language = card.language))
        db.writableDatabase.apply {
            execSQL("UPDATE collection_edit SET language = ?", arrayOf(card.language))
            execSQL(
                "UPDATE collection_position SET language = ?, payload = ? WHERE slot = 2",
                arrayOf(card.language, Json.encodeToString(old))
            )
            version = 6
        }
        reopen()
        val summary = repository.galleryOptions.first()
        assertEquals(listOf("en"), summary.languages)
        assertEquals(mapOf("en" to 3L), summary.counts[Facet.LANGUAGE])
        val combined = repository.gallery(query, 0, 10).first().single()
        val local = combined.positions.single { it.key != english.key }
        repository.adjust(source, local, 1)
        assertEquals(2, repository.position(local.key).first()?.quantity)
        assertEquals(add, repository.nextForDelivery(source))
    }

    @Test fun manualReplacementKeepsSetMetadataWithoutInheritingCardPropertiesOrProgress() = runBlocking {
        desktop.publish(listOf(english))
        sync()
        val card = ManualCard("Bell", "en", Finish.NONFOIL, 1, "grd", collectorNumber = "999")
        val add = edit(Change.Add(card))
        repository.enqueue(add)
        val removal = edit(english.changeTo(0))
        repository.enqueue(removal)
        reopen()
        val options = repository.galleryOptions.first()
        val album = options.albums.browse("Paper Garden", null, SetOrder.NAME).single()
        assertEquals(2024, album.year)
        assertEquals(10, album.size)
        assertEquals(0, album.owned)
        assertEquals(1L, options.copies)
        assertEquals(mapOf("unknown" to 1L), options.counts[Facet.RARITY])
        assertEquals(album, repository.albumOptions("grd").first().albums.single())
        val local = repository.gallery(GalleryQuery(), 0, 1).first().single().positions.single()
        assertEquals(english.setName, local.setName)
        repository.cancelUnsent(removal.operationId)
        assertEquals(1, repository.galleryOptions.first().albums.single().owned)
        assertEquals(add, repository.nextForDelivery(source))
    }

    @Test fun manualReplacementKeepsUniverseAndFactionsOnlyForTheExactNumber() = runBlocking {
        val original = english.copy(gallery = checkNotNull(english.gallery).copy(universe = "godzilla"))
        desktop.publish(listOf(original))
        sync()
        val card = ManualCard("Sail", "de", Finish.FOIL, 1, "GRD", collectorNumber = "7a")
        val replacement = edit(Change.Add(card))
        repository.enqueue(replacement)
        repository.enqueue(edit(original.changeTo(0)))
        repository.enqueue(edit(Change.Add(card.copy(collectorNumber = "007a"))))
        reopen()

        val filters = mapOf(Facet.UNIVERSE to "godzilla", Facet.FACTION to "Sailmakers")
        val row = repository.gallery(GalleryQuery(filters = filters), 0, 10).first().single()
        assertEquals(Variant(original.groupId, "de", Finish.FOIL), row.variant)
        val albums = repository.galleryOptions.first().albums
        assertEquals("grd", albums.browse("", "godzilla", SetOrder.NAME).single().code)
        repository.cancelUnsent(replacement.operationId)
        val remaining = repository.galleryOptions.first()
        assertTrue(remaining.albums.browse("", "crossovers", SetOrder.NAME).isEmpty())
        assertEquals(setOf("unknown"), remaining.choices[Facet.UNIVERSE])
        assertEquals(setOf(""), remaining.choices[Facet.FACTION])
    }

    @Test fun legacyReplacementKeepsSavedProgressAfterUpgradeAndHidesUnknownProgress() = runBlocking {
        val legacy = english.copy(gallery = null, setSize = 10, setOwned = 1)
        desktop.publish(listOf(legacy))
        sync()
        val add = edit(Change.Add(ManualCard("Sail", "de", Finish.FOIL, 1, "grd", collectorNumber = "7a")))
        repository.enqueue(add)
        repository.enqueue(edit(legacy.changeTo(0)))
        suspend fun album() = repository.albumOptions("grd").first().albums.single()
        assertEquals(0.1, checkNotNull(album().completion), 0.0001)

        // Version 8 synthesized a non-eligible number even for snapshots without gallery_v1.
        val local = repository.gallery(GalleryQuery(), 0, 10).first().single().positions.single()
        val old = local.copy(setOwned = null, gallery = checkNotNull(english.gallery).copy(countsForProgress = false))
        db.writableDatabase.apply {
            execSQL(
                "UPDATE collection_position SET payload = ? WHERE printing_id = ?",
                arrayOf(Json.encodeToString(old), old.key.printingId)
            )
            version = 8
        }
        reopen()
        assertEquals(0.1, checkNotNull(album().completion), 0.0001)
        assertNull(repository.position(local.key).first()?.gallery)
        desktop.supportsEdits = false
        desktop.publish(listOf(legacy.copy(setOwned = null)))
        sync()
        assertNull(album().completion)
        assertEquals(add, repository.nextForDelivery(source))
    }

    @Test fun replacingTheLastCopyKeepsOnlyExactConfirmedNumbersInProgress() = runBlocking {
        desktop.publish(listOf(english))
        sync()
        val card = ManualCard("Sail", "de", Finish.FOIL, 1, "GRD", collectorNumber = "7a")
        val add = edit(Change.Add(card))
        repository.enqueue(add)
        repository.enqueue(edit(english.changeTo(0)))
        repository.enqueue(edit(Change.Add(card.copy(collectorNumber = "007a"))))
        suspend fun owned() = repository.albumOptions("grd").first().albums.single().owned
        assertEquals(1, owned())
        val tile = repository.details(Variant(english.groupId, "de", Finish.FOIL)).first()
        val local = checkNotNull(tile).positions.single()
        val old = local.copy(gallery = checkNotNull(local.gallery).copy(countsForProgress = false))
        db.writableDatabase.apply {
            execSQL(
                "UPDATE collection_position SET payload = ? WHERE printing_id = ?",
                arrayOf(Json.encodeToString(old), old.key.printingId)
            )
            version = 7
        }
        reopen()
        assertEquals(1, owned())
        repository.cancelUnsent(add.operationId)
        assertEquals(0, owned())
    }

    @Test fun upgradeRegroupsExistingManualCopiesWithoutResendingAnEdit() = runBlocking {
        desktop.publish(cards)
        sync()
        val add = edit(Change.Add(ManualCard("Sail", "de", Finish.FOIL, 1, "grd", collectorNumber = "7a")))
        repository.enqueue(add)
        assertEquals(add, repository.nextForDelivery(source))
        val queued = repository.pending.first().single().display()
        val old = queued.copy(groupId = queued.key.printingId)
        db.writableDatabase.apply {
            execSQL(
                "UPDATE collection_position SET group_id = ?, payload = ? WHERE printing_id = ?",
                arrayOf(old.groupId, Json.encodeToString(old), old.key.printingId)
            )
            version = 5
        }
        reopen()
        val tile = repository.details(Variant(foil.groupId, "de", Finish.FOIL)).first()
        assertEquals(2, tile?.positions?.size)
        assertTrue(repository.pending.first().single().sent)
        assertEquals(add, repository.nextForDelivery(source))
    }

    @Test fun sameRevisionRefreshesMetadataWhileLocalQuantityAndRequestSurvive() = runBlocking {
        val old = english.copy(name = "Old name", gallery = null, setSize = null, setOwned = null)
        desktop.publish(listOf(old))
        sync()
        repository.adjust(source, old, 1)
        val original = repository.pending.first().single().edit
        desktop.supportsEdits = false
        desktop.publish(listOf(english))
        sync()
        reopen()

        val query = GalleryQuery(search = english.name, filters = mapOf(Facet.FACTION to "Sailmakers"))
        val row = repository.gallery(query, 0, 10).first().single()
        assertEquals(english.copy(quantity = 3), row.positions.single())
        assertTrue(repository.gallery(query.copy(search = "Old name"), 0, 10).first().isEmpty())
        val album = repository.albumOptions("grd").first().albums.single()
        assertEquals(0.1, checkNotNull(album.completion), 0.0001)
        assertEquals(original, repository.nextForDelivery(source))

        val refreshed = english.copy(gallery = checkNotNull(english.gallery).copy(factions = listOf("Gardeners")))
        desktop.publish(listOf(refreshed))
        sync()
        assertEquals(refreshed.copy(quantity = 3), repository.position(english.key).first())
        assertTrue(repository.gallery(query, 0, 10).first().isEmpty())
        assertTrue(repository.pending.first().single().sent)
        assertEquals(original, repository.nextForDelivery(source))
        assertTrue(desktop.received.isEmpty())
    }

    @Test fun downloadOnlyPeerKeepsEditsCancellableAndStillRefreshesOtherCards() = runBlocking {
        desktop.publish(cards)
        sync()
        val add = edit(Change.Add(ManualCard("Bell", "en", Finish.FOIL, 1)))
        repository.enqueue(add)
        repository.adjust(source, foil, 1)
        desktop.supportsEdits = false
        val changed = english.copy(quantity = 6, revision = "updated")
        desktop.publish(cards - english + changed)
        val result = sync()
        assertTrue(result.changed && !result.supportsEdits)
        reopen()
        assertTrue(!sync().changed)
        assertTrue(desktop.received.isEmpty())
        assertEquals(changed, repository.position(english.key).first())
        assertEquals(2, repository.position(foil.key).first()?.quantity)
        repository.cancelUnsent(add.operationId)
        val pending = repository.pending.first().single()
        assertTrue(!pending.sent)
        desktop.supportsEdits = true
        desktop.reply = { Outcome.Applied(foil.key, 2, "committed") }
        desktop.publish(listOf(changed, foil.copy(quantity = 2, revision = "committed")))
        sync()
        assertEquals(listOf(pending.edit), desktop.received)
        assertTrue(repository.pending.first().isEmpty())
    }

    @Test fun localAdditionsSortByActionOrderAcrossRestartCancellationAndConfirmation() = runBlocking {
        val newer = english.copy(lastAddedAt = Long.MAX_VALUE)
        val undated = cards.first { it.set == null }
        desktop.publish(listOf(foil, newer, undated))
        sync()
        suspend fun ids(order: CardOrder = CardOrder.RECENT) =
            repository.gallery(GalleryQuery(order = order), 0, 10).first().map { it.positions.single().key }
        assertEquals(listOf(newer.key, foil.key, undated.key), ids())
        repository.adjust(source, foil, 1)
        val add = edit(Change.Add(ManualCard("Bell", "en", Finish.NONFOIL, 1, "grd", collectorNumber = "999")))
        repository.enqueue(add)
        val local = repository.pending.first().single { it.edit == add }.display()
        assertEquals(listOf(local.key, foil.key, newer.key, undated.key), ids())
        assertEquals(1, repository.albumOptions("grd").first().albums.single().owned)
        repository.adjust(source, foil, 1)
        reopen()
        assertEquals(listOf(foil.key, local.key, newer.key, undated.key), ids())
        assertEquals(listOf(newer.key, local.key, foil.key, undated.key), ids(CardOrder.OLDEST))
        assertEquals(foil.lastAddedAt, repository.position(foil.key).first()?.lastAddedAt)
        repository.cancelUnsent(add.operationId)
        repository.adjust(source, newer, -1)
        assertEquals(foil.key, ids().first())
        val accepted = foil.copy(quantity = 3, revision = "saved", lastAddedAt = 1234)
        val decreased = newer.copy(quantity = 1, revision = "less")
        desktop.publish(listOf(accepted, decreased, undated))
        desktop.reply = { edit ->
            val saved = if ((edit.change as Change.SetQuantity).key == foil.key) accepted else decreased
            Outcome.Applied(saved.key, saved.quantity, saved.revision)
        }
        sync()
        assertEquals(listOf(newer.key, foil.key, undated.key), ids())
        assertEquals(accepted, repository.position(foil.key).first())
    }

    @Test fun upgradingAnOlderQueuePreservesFrozenDeliveryAndIndexesUnsentAdditions() = runBlocking {
        desktop.publish(cards)
        sync()
        repository.adjust(source, foil, 1)
        val frozen = repository.nextForDelivery(source)
        val add = edit(Change.Add(ManualCard("Bell", "en", Finish.FOIL, 1)))
        repository.enqueue(add)
        val queued = repository.pending.first()
        val database = db.writableDatabase
        for (item in queued) {
            database.execSQL(
                "UPDATE collection_edit SET payload = ? WHERE id = ?",
                arrayOf(Json.encodeToString(item.copy(localAddition = null)), item.edit.operationId.toString())
            )
        }
        database.execSQL("UPDATE collection_position SET local_addition = NULL")
        database.version = 4
        reopen()
        val recent = repository.gallery(GalleryQuery(), 0, 2).first()
        assertEquals(listOf(queued.last().display().key, foil.key), recent.map { it.positions.single().key })
        assertEquals(frozen, repository.nextForDelivery(source))
        repository.cancelUnsent(add.operationId)
        assertTrue(repository.pending.first().single().sent)
    }

    @Test fun rapidTapsLostReplyAndLaterEditSurviveFailedDownload() = runBlocking {
        desktop.publish(cards)
        sync()
        repeat(2) { repository.adjust(source, foil, 1) }
        assertEquals(3, repository.position(foil.key).first()?.quantity)
        assertEquals(1, repository.pending.first().size)
        desktop.reply = { throw IOException("reply lost") }
        assertThrows(IOException::class.java) { runBlocking { sync() } }
        val frozen = desktop.received.single()
        assertEquals(foil.changeTo(3), frozen.change)
        reopen()
        repository.adjust(source, foil, 1)
        val accepted = foil.copy(quantity = 3, revision = "updated")
        desktop.publish(cards - foil + accepted)
        desktop.reply = { Outcome.Applied(foil.key, 3, accepted.revision) }
        desktop.interrupt = true
        assertThrows(IOException::class.java) { runBlocking { sync() } }
        assertEquals(listOf(frozen, frozen), desktop.received)
        reopen()
        assertEquals(4, repository.position(foil.key).first()?.quantity)
        desktop.interrupt = false
        sync()
        assertEquals(2, desktop.received.size)
        val later = repository.pending.first().single()
        assertNotEquals(frozen.operationId, later.edit.operationId)
        assertEquals(accepted.changeTo(4), later.edit.change)
        desktop.publish(cards - foil + accepted.copy(quantity = 4, revision = "final"))
        desktop.reply = { Outcome.Applied(foil.key, 4, "final") }
        sync()
        sync()
        assertEquals(4, repository.position(foil.key).first()?.quantity)
        assertTrue(repository.pending.first().isEmpty())
    }

    @Test fun exactRemovalCanBeCancelledAndDoesNotTouchItsNeighbours() = runBlocking {
        desktop.publish(cards)
        sync()
        val river = repository.gallery(GalleryQuery(set = "rvr"), 0, 10).first().single()
        val target = river.positions.first()
        val removal = edit(target.changeTo(0))
        repository.enqueue(removal)
        reopen()
        assertEquals(river.positions.drop(1), repository.details(river.variant).first()?.positions)
        assertEquals(0, repository.pending.first().single().desired)
        repository.cancelUnsent(removal.operationId)
        assertEquals(river, repository.details(river.variant).first())
        repository.enqueue(edit(foil.changeTo(0)))
        assertNull(repository.position(foil.key).first())
        assertTrue(repository.pending.first().single().original?.inDeck == true)
        desktop.reply = { Outcome.Applied(foil.key, 0, null) }
        desktop.publish(cards - foil)
        sync()
        assertEquals(1, desktop.received.size)
        assertEquals(english, repository.position(english.key).first())
        assertEquals(2, repository.gallery(GalleryQuery(set = "grd"), 0, 10).first().size)
    }

    @Test fun staleRemovalNeedsNewReviewAndMissingPositionIsNeverRecreated() = runBlocking {
        val two = foil.copy(quantity = 2)
        desktop.publish(listOf(two, english))
        sync()
        val removal = edit(two.changeTo(0))
        repository.enqueue(removal)
        repository.adjust(source, english, 1)
        val three = foil.copy(quantity = 3, revision = "three")
        val other = english.copy(quantity = english.quantity + 1, revision = "other")
        desktop.reply = {
            if (it == removal) Outcome.Conflict(three) else Outcome.Applied(other.key, other.quantity, other.revision)
        }
        desktop.publish(listOf(three, other))
        sync()
        reopen()
        assertEquals(other, repository.position(other.key).first())
        assertEquals(three, repository.position(three.key).first())
        val conflict = repository.pending.first().single()
        assertEquals(two, conflict.original)
        assertEquals(0, conflict.desired)
        assertEquals(three, conflict.current)
        sync()
        assertEquals(2, desktop.received.size)
        val reviewed = edit(three.changeTo(0))
        repository.resolve(removal.operationId, reviewed)
        desktop.reply = { Outcome.Conflict(null) }
        desktop.publish(listOf(other))
        sync()
        assertEquals(reviewed, desktop.received.last())
        assertNull(repository.pending.first().single().current)
        assertThrows(IllegalArgumentException::class.java) {
            runBlocking { repository.resolve(reviewed.operationId, edit(three.changeTo(0))) }
        }
        repository.resolve(reviewed.operationId, null)
        sync()
        assertEquals(3, desktop.received.size)
    }

    @Test fun settledQuantityDoesNotBlockALaterChangeToAMergedAddition() = runBlocking {
        desktop.publish(listOf(english))
        sync()
        val increase = edit(english.changeTo(3))
        val add = edit(Change.Add(ManualCard("Paper Sail", "en", Finish.NONFOIL, 1, "grd", collectorNumber = "7a")))
        repository.enqueue(increase)
        repository.enqueue(add)
        assertEquals(increase, repository.nextForDelivery(source))
        repository.recordReply(source, EditReply(increase.operationId, Outcome.Applied(english.key, 3, "three")))
        assertEquals(add, repository.nextForDelivery(source))
        val temporary = repository.pending.first().single { it.edit == add }.display()
        repository.adjust(source, temporary, 1)
        repository.recordReply(source, EditReply(add.operationId, Outcome.Applied(english.key, 4, "four")))
        val merged = english.copy(quantity = 4, revision = "four")
        desktop.publish(listOf(merged))
        sync()
        reopen()
        assertEquals(5, repository.position(english.key).first()?.quantity)
        val followUp = repository.pending.first().single()
        assertEquals(merged.changeTo(5), followUp.edit.change)
        assertEquals(followUp.edit, repository.nextForDelivery(source))
        desktop.reply = { Outcome.Applied(english.key, 5, "five") }
        desktop.publish(listOf(merged.copy(quantity = 5, revision = "five")))
        sync()
        assertEquals(listOf(followUp.edit), desktop.received)
        assertTrue(repository.pending.first().isEmpty())
    }

    @Test fun manualCardCanBeCancelledOrEditedDuringDeliveryAndMergedWithAnExistingPosition() = runBlocking {
        desktop.publish(cards)
        sync()
        val card = ManualCard("Bell", "Ancient Greek", Finish.FOIL, 2, collectorNumber = "7a")
        val cancelled = edit(Change.Add(card))
        repository.enqueue(cancelled)
        val temporary = repository.pending.first().single().display()
        assertNull(temporary.set)
        assertEquals("7a", temporary.collectorNumber)
        assertEquals("ancient greek", temporary.key.language)
        repository.enqueue(edit(temporary.changeTo(0)))
        sync()
        assertTrue(desktop.received.isEmpty())
        val add = edit(Change.Add(card))
        repository.enqueue(add)
        val local = repository.pending.first().single().display()
        assertEquals(add, repository.nextForDelivery(source))
        repository.adjust(source, local, 1)
        reopen()
        val saved = local.copy(
            key = local.key.copy(printingId = "saved"),
            groupId = "manual",
            quantity = 5,
            revision = "saved"
        )
        desktop.reply = { Outcome.Applied(saved.key, 5, saved.revision) }
        desktop.publish(cards + saved)
        sync()
        assertEquals(add, desktop.received.single())
        assertNull(repository.position(local.key).first())
        assertEquals(6, repository.position(saved.key).first()?.quantity)
        assertEquals(saved.changeTo(6), repository.pending.first().single().edit.change)
    }

    @Test fun midSyncRestoreCannotBeReviewedUntilTheReplacementSnapshotArrives() = runBlocking {
        desktop.publish(cards)
        sync()
        repository.adjust(source, foil, 1)
        val restored = source.copy(generation = UUID.randomUUID())
        desktop.reply = {
            desktop.source = restored
            desktop.publish(cards)
            Outcome.Restored(restored)
        }
        desktop.interrupt = true
        assertThrows(IOException::class.java) { runBlocking { sync() } }
        reopen()
        val pending = repository.pending.first().single()
        assertTrue(pending.awaitingSnapshot)
        assertThrows(IllegalArgumentException::class.java) {
            runBlocking { repository.resolve(pending.edit.operationId, edit(foil.changeTo(2))) }
        }
        desktop.interrupt = false
        sync()
        assertEquals(1, desktop.received.size)
        assertEquals(foil, repository.pending.first().single().current)
        repository.resolve(pending.edit.operationId, null)
        assertTrue(repository.pending.first().isEmpty())
    }

    @Test fun returningToACollectionSettlesLostAdditionBeforePublishingItsSnapshot() = runBlocking {
        desktop.publish(listOf(english))
        sync()
        val add = edit(Change.Add(ManualCard("Folded Kite", "en", Finish.NONFOIL, 1)))
        repository.enqueue(add)
        desktop.reply = { throw IOException("reply lost") }
        assertThrows(IOException::class.java) { runBlocking { sync() } }
        val unsent = edit(Change.Add(ManualCard("Another", "en", Finish.FOIL, 1)))
        repository.enqueue(unsent)

        val other = Source(UUID.randomUUID(), UUID.randomUUID())
        desktop.source = other
        desktop.publish(listOf(foil))
        sync(other)
        repository.adjust(other, foil, 1)
        reopen()
        val saved = cards.single { it.key.printingId == "local-a" }
        desktop.source = source
        desktop.publish(listOf(english, saved))
        desktop.reply = {
            assertEquals(add, it)
            Outcome.Applied(saved.key, saved.quantity, saved.revision)
        }
        desktop.interrupt = true
        assertThrows(IOException::class.java) { runBlocking { sync() } }
        assertEquals(listOf(add, add), desktop.received)
        assertEquals(other, repository.confirmed.first()?.source)
        assertEquals(2, repository.position(foil.key).first()?.quantity)
        reopen()
        desktop.interrupt = false
        sync()
        assertEquals(listOf(add, add), desktop.received)
        val matches = repository.gallery(GalleryQuery(search = saved.name), 0, 10).first()
        assertEquals(listOf(saved), matches.single().positions)
        assertEquals(unsent, repository.pending.first().single().edit)
        repository.cancelUnsent(unsent.operationId)
        assertEquals(3L, repository.galleryOptions.first().copies)
    }

    @Test fun lostReplyFromBeforeRestoreIsNeverRetriedOnReturn() = runBlocking {
        desktop.publish(listOf(english))
        sync()
        val add = edit(Change.Add(ManualCard("Folded Kite", "en", Finish.NONFOIL, 1)))
        repository.enqueue(add)
        assertEquals(add, repository.nextForDelivery(source))
        desktop.source = Source(UUID.randomUUID(), UUID.randomUUID())
        desktop.publish(listOf(foil))
        sync(desktop.source)
        val restored = source.copy(generation = UUID.randomUUID())
        desktop.source = restored
        desktop.publish(listOf(english))
        sync()
        assertEquals(Outcome.Restored(restored), repository.pending.first().single().outcome)
        assertTrue(desktop.received.isEmpty())
    }

    @Test fun revocationSwitchAndRestoreDoNotReplayPendingWork() = runBlocking {
        desktop.publish(cards)
        sync()
        repository.adjust(source, foil, 1)
        desktop.authorized = false
        assertThrows(CollectionPairingFailure::class.java) { runBlocking { sync() } }
        assertEquals(1, repository.pending.first().size)
        desktop.authorized = true
        desktop.source = Source(UUID.randomUUID(), UUID.randomUUID())
        desktop.publish(cards)
        sync(desktop.source)
        assertTrue(repository.pending.first().isEmpty())
        assertEquals(foil, repository.position(foil.key).first())
        val restored = source.copy(generation = UUID.randomUUID())
        desktop.source = restored
        val changed = foil.copy(quantity = 8, revision = "restored")
        desktop.publish(listOf(changed))
        sync()
        reopen()
        val item = repository.pending.first().single()
        assertEquals(Outcome.Restored(restored), item.outcome)
        assertEquals(changed, item.current)
        assertTrue(desktop.received.isEmpty())
        repository.resolve(item.edit.operationId, Edit(restored, UUID.randomUUID(), changed.changeTo(2)))
        assertEquals(changed.changeTo(2), repository.nextForDelivery(restored)?.change)
    }

    @Test fun onlyVerifiedAddressesReplaceTheLastDesktopAndNetworkErrorsPreserveEdits() = runBlocking {
        desktop.publish(cards)
        sync()
        repository.adjust(source, foil, 1)
        val pending = repository.pending.first()
        val previous = SavedCollectionPairing(
            "https://192.168.10.2:8766",
            "a".repeat(64),
            Paired(UUID.randomUUID(), "b".repeat(64), source)
        )
        val unrelated = "https://192.168.2.3:8766"
        val moved = requireNotNull(manualEndpoint("10.0.0.3", "54321"))
        var saved: SavedCollectionPairing? = null
        var issue = PairingProblem.UNREACHABLE
        val network = CollectionPairingClient { candidate ->
            check(candidate.publicKeySha256 == previous.publicKeySha256)
            when (candidate.endpoint) {
                moved -> desktop
                unrelated -> throw CollectionPairingFailure(PairingProblem.KEY_CHANGED)
                else -> throw CollectionPairingFailure(issue)
            }
        }
        for (error in listOf(PairingProblem.NETWORK_DENIED, PairingProblem.UNREACHABLE)) {
            issue = error
            val result = assertThrows(CollectionPairingFailure::class.java) {
                runBlocking {
                    network.sync(previous, repository, discover = { emptyList() }, verified = { saved = it })
                }
            }
            assertEquals(error, result.problem)
            assertNull(saved)
            assertEquals(pending, repository.pending.first())
        }
        assertThrows(CollectionPairingFailure::class.java) {
            runBlocking { network.sync(previous, repository, manual = unrelated, verified = { saved = it }) }
        }
        assertNull(saved)
        assertTrue(desktop.received.isEmpty())
        desktop.reply = { Outcome.Applied(foil.key, 2, "committed") }
        desktop.publish(cards - foil + foil.copy(quantity = 2, revision = "committed"))
        network.sync(previous, repository, discover = { listOf(unrelated, moved) }, verified = { saved = it })
        assertEquals(moved, saved?.endpoint)
        assertEquals(previous.grant.deviceId, saved?.grant?.deviceId)
        assertEquals(pending.single().edit, desktop.received.single())
        assertTrue(repository.pending.first().isEmpty())
    }

    @Test fun clearingTheLocalCopyRefusesUnsettledChangesAndAllowsFreshSync() = runBlocking {
        desktop.publish(cards)
        sync()
        repository.adjust(source, foil, 1)
        assertTrue(!repository.clearLocalCopy())
        reopen()
        assertEquals(2, repository.position(foil.key).first()?.quantity)
        repository.cancelUnsent(repository.pending.first().single().edit.operationId)
        assertTrue(repository.clearLocalCopy())
        reopen()
        assertNull(repository.confirmed.first())
        assertNull(repository.position(foil.key).first())
        sync()
        assertEquals(foil, repository.position(foil.key).first())
        assertTrue(desktop.received.isEmpty())
    }

    private class Desktop(var source: Source) : CollectionTransport {
        var authorized = true
        var supportsEdits = true
        var interrupt = false
        var reply: (Edit) -> Outcome = { error("unexpected edit") }
        val received = mutableListOf<Edit>()
        private lateinit var manifest: Manifest
        private lateinit var bytes: ByteArray

        fun publish(cards: List<Position>) {
            bytes = Json.encodeToString(cards).encodeToByteArray()
            val hash = MessageDigest.getInstance("SHA-256").digest(bytes).toHexString()
            manifest = Manifest(source, hash, cards.size, listOf(Chunk(bytes.size, cards.size, hash)))
        }

        override fun request(
            path: String,
            credential: String?,
            data: String?,
            readTimeoutMillis: Int,
            responseLimit: Int
        ): CollectionReply {
            if (!authorized) return CollectionReply(401, null)
            if (path == "/collection/v1/source") {
                return CollectionReply(200, Json.encodeToString(Message(Protocol.V1, source)), supportsEdits)
            }
            check(path == "/collection/v1/edits")
            val edit = Json.decodeFromString<Message<Edit>>(requireNotNull(data)).body
            received.add(edit)
            val result = EditReply(edit.operationId, reply(edit))
            return CollectionReply(200, Json.encodeToString(Message(Protocol.V1, result)))
        }

        override fun download(
            path: String,
            credential: String,
            gzip: Boolean,
            read: (InputStream) -> ByteArray
        ): ByteArray {
            if (path == "/collection/v1/manifest") {
                return Json.encodeToString(Message(Protocol.V1, manifest)).encodeToByteArray()
            }
            if (interrupt) throw IOException("partial transfer")
            check(path == "/collection/v1/snapshots/${manifest.snapshotId}/0")
            return bytes
        }
    }
}
