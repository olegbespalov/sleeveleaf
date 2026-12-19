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

    private suspend fun sync(origin: Source = source) {
        val pairing = SavedCollectionPairing(
            "https://192.168.10.2:8766",
            "a".repeat(64),
            Paired(UUID.randomUUID(), "b".repeat(64), origin)
        )
        client.sync(pairing, repository)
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

    @Test fun manualCardCanBeCancelledOrEditedDuringDeliveryAndMergedWithAnExistingPosition() = runBlocking {
        desktop.publish(cards)
        sync()
        val card = ManualCard("Bell", "Ancient Greek", Finish.FOIL, 2, collectorNumber = "7a")
        val cancelled = edit(Change.Add(card))
        repository.enqueue(cancelled)
        val temporary = repository.pending.first().single().display()
        assertNull(temporary.set)
        assertEquals("7a", temporary.collectorNumber)
        assertEquals("Ancient Greek", temporary.key.language)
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
                return CollectionReply(200, Json.encodeToString(Message(Protocol.V1, source)))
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
