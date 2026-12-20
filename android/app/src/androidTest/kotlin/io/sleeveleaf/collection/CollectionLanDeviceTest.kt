package io.sleeveleaf.collection

import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.sleeveleaf.scanner.DraftFile
import io.sleeveleaf.scanner.DraftLine
import io.sleeveleaf.scanner.PairClient
import io.sleeveleaf.scanner.SavedDraft
import java.io.EOFException
import java.io.File
import java.net.URI
import java.util.Base64
import java.util.UUID
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CollectionLanDeviceTest {
    @Test fun pairedDesktopMoveAndLostReply() {
        val parameter = InstrumentationRegistry.getArguments().getString("collectionFixture")
        assumeTrue(!parameter.isNullOrBlank())
        val config = JSONObject(String(Base64.getUrlDecoder().decode(parameter)))
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val root = File(context.noBackupFilesDir, "test-${UUID.randomUUID()}")
        val database = "${root.name}.db"
        check(root.mkdir())
        try {
            runBlocking {
                val store = CollectionPairingStore(File(root, "peer"))
                val cache = CollectionArtwork(File(root, "art"))
                val client = CollectionPairingClient()
                val saved = client.pair(config.getJSONObject("code").toString(), "AgentPhone")
                store.write(saved)
                val source = saved.grant.source
                val moved = URI(config.getString("moved"))
                check(moved.host != URI(saved.endpoint).host && moved.port != URI(saved.endpoint).port)
                val address = requireNotNull(manualEndpoint(moved.host, moved.port.toString()))
                val receiver = checkNotNull(client.scannerSession(saved) { emptyList() })
                assertEquals(source, receiver.source)
                val scanner = PairClient(receiver.session)
                val index = scanner.index()
                assertEquals(receiver.set, index.code)
                CollectionSnapshotDatabase(context, database).use { db ->
                    val result = client.sync(saved, SqliteCollectionRepository(db))
                    assertTrue(result.changed)
                    assertTrue(result.supportsEdits)
                }
                val draft = DraftFile(File(root, "scanner.json"))
                draft.write(
                    SavedDraft(
                        index,
                        listOf(DraftLine("ja-47a", "ja", "foil", 2)),
                        id = UUID.randomUUID().toString(),
                        pending = true
                    )
                )
                CollectionSnapshotDatabase(context, database).use { db ->
                    val offline = SqliteCollectionRepository(db)
                    val foil = offline.gallery(GalleryQuery(search = "Binder B"), 0, 10)
                        .first().single().positions.single()
                    assertEquals("de", foil.key.language)
                    assertEquals(Finish.FOIL, foil.key.finish)
                    assertTrue(foil.inDeck)
                    assertEquals(setOf("Dawn", "Dusk"), offline.decks.first().values.toSet())
                    assertEquals(2, foil.details?.decks?.size)
                    assertEquals(4L, offline.activity(10).first().single().counts.copies)
                    assertTrue(foil.details?.rules?.single()?.text?.contains("Synthetic Oracle") == true)
                    val album = offline.albumOptions("demo").first()
                    assertEquals(1, album.unique)
                    assertEquals(4L, album.copies)
                    assertEquals(2L, album.foils)
                    assertEquals(4L, album.counts[Facet.TYPE]?.get("artifact"))
                    assertEquals(4L, album.counts[Facet.COLOR]?.get("colorless"))
                    assertEquals(4L, album.counts[Facet.RARITY]?.get("rare"))
                    assertEquals(0.5, checkNotNull(album.albums.single().completion), 0.0001)
                    val byArtist = GalleryQuery(foilsOnly = true, filters = mapOf(Facet.ARTIST to "Example Artist"))
                    assertEquals(2, offline.gallery(byArtist, 0, 10).first().size)
                    offline.adjust(source, foil, 1)
                    assertEquals(2, offline.position(foil.key).first()?.quantity)
                    for (id in offline.decks.first().keys) {
                        assertEquals(2L, offline.deckOptions(id).first().copies)
                    }
                }
                withTimeout(10_000) {
                    while (true) {
                        try {
                            client.reconnect(saved, null) { emptyList() }
                        } catch (failure: CollectionPairingFailure) {
                            if (failure.problem != PairingProblem.UNREACHABLE) throw failure
                            break
                        }
                        delay(100)
                    }
                }
                val discovered = discoverDesktops(context)
                Log.i("SleeveleafTest", "Multicast discovered moved service: ${address in discovered}")
                val previous = requireNotNull(store.read())
                if (address in discovered) {
                    assertEquals(address, client.reconnect(previous, null) { discovered }.first.endpoint)
                }
                CollectionSnapshotDatabase(context, database).use { db ->
                    val repo = SqliteCollectionRepository(db)
                    val frozen = repo.pending.first().single().edit
                    val interrupted = CollectionPairingClient { LoseEditReply(client.transport(it)) }
                    assertThrows(EOFException::class.java) {
                        runBlocking { interrupted.sync(previous, repo, manual = address, verified = store::write) }
                    }
                    assertEquals(frozen, repo.pending.first().single().edit)
                }
                val peer = requireNotNull(store.read())
                assertEquals(address, peer.endpoint)
                assertEquals(saved.grant.deviceId, peer.grant.deviceId)
                CollectionSnapshotDatabase(context, database).use { db ->
                    val repo = SqliteCollectionRepository(db)
                    val updated = client.sync(peer, repo)
                    assertTrue(updated.previewChanges)
                    val foil = repo.gallery(GalleryQuery(search = "Binder B"), 0, 10)
                        .first().single().positions.single()
                    assertEquals(2, foil.quantity)
                    assertTrue(repo.pending.first().isEmpty())
                    repeat(2) {
                        cache.refresh(
                            peer,
                            client.transport(peer),
                            source,
                            repo.previewIds(),
                            previewChanges = updated.previewChanges,
                            zoom = updated.zoom
                        )
                    }
                    assertNotNull(cache.observe(source, foil.key.printingId).first())
                    val zoom = cache.observe(source, foil.key.printingId, zoom = true).first()
                    assertEquals(680, zoom?.height)
                    repo.enqueue(Edit(source, UUID.randomUUID(), foil.changeTo(0)))
                    cache.clear()
                    assertNull(cache.observe(source, foil.key.printingId).first())
                    assertEquals(1, repo.pending.first().size)
                    assertTrue(draft.read().pending)
                    assertFalse(scanner.send(draft.read()))
                    assertTrue(scanner.send(draft.read()))
                    client.sync(peer, repo)
                    assertNull(repo.position(foil.key).first())
                    assertEquals(listOf(2L, 1L, 4L), repo.activity(10).first().map { it.counts.copies })
                    for (id in repo.decks.first().keys) {
                        assertEquals(0L, repo.deckOptions(id).first().copies)
                    }
                    val positions = repo.gallery(GalleryQuery(), 0, 10).first().flatMap { it.positions }
                    assertEquals(3, positions.size)
                    assertEquals(2, positions.single { it.key.language == "ja" }.quantity)
                    assertEquals(2, positions.single { it.key.language == "en" }.quantity)
                    assertEquals(1, positions.single { it.key.finish == Finish.ETCHED }.quantity)
                    Log.i("SleeveleafTest", "Direct transfer, retries and removal passed")
                }
            }
        } finally {
            context.deleteDatabase(database)
            root.deleteRecursively()
        }
    }

    private class LoseEditReply(private val peer: CollectionTransport) : CollectionTransport by peer {
        override fun request(
            path: String,
            credential: String?,
            data: String?,
            readTimeoutMillis: Int,
            responseLimit: Int
        ): CollectionReply {
            val reply = peer.request(path, credential, data, readTimeoutMillis, responseLimit)
            if (path == "/collection/v1/edits" && reply.status == 200) throw EOFException()
            return reply
        }
    }
}
