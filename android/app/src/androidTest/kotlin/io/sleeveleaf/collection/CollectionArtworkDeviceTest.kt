package io.sleeveleaf.collection

import android.graphics.Bitmap
import android.graphics.Color
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.UiLanguage
import io.sleeveleaf.scanner.UiLocalization
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.security.MessageDigest
import java.util.UUID
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CollectionArtworkDeviceTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val root = File(context.cacheDir, "art-test-${UUID.randomUUID()}")
    private val source = Source(UUID.randomUUID(), UUID.randomUUID())
    private val peer = SavedCollectionPairing(
        "https://192.168.10.1:8766",
        "a".repeat(64),
        Paired(UUID.randomUUID(), "b".repeat(64), source)
    )

    @After fun close() {
        root.deleteRecursively()
    }

    private fun jpeg(color: Int, width: Int = 40, height: Int = 56): ByteArray {
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        bitmap.eraseColor(color)
        val data = ByteArrayOutputStream()
        check(bitmap.compress(Bitmap.CompressFormat.JPEG, 90, data))
        bitmap.recycle()
        return data.toByteArray()
    }

    @Test fun versionCheckSkipsUnchangedPagesButStillRepairsFilesAndAppliesDeltas() = runBlocking {
        val images = mapOf("a" to jpeg(Color.GREEN), "b" to jpeg(Color.BLUE))
        val data = Previews(source, images)
        val cache = CollectionArtwork(root)
        val ids = images.keys + List(24_998) { "printing-$it" }
        var checks = 0
        var remote = data.hashes.filterKeys { it == "a" }
        var delta: Map<String, String?>? = remote
        val transport = object : CollectionTransport by data {
            override fun request(
                path: String,
                credential: String?,
                data: String?,
                readTimeoutMillis: Int,
                responseLimit: Int
            ): CollectionReply {
                assertEquals("/collection/v1/previews/changes", path)
                val check = Json.decodeFromString<Message<PreviewCheck>>(checkNotNull(data)).body
                assertEquals(source, check.source)
                if (checks == 1) assertEquals(previewVersion(remote), check.base)
                checks++
                val changes = PreviewChanges(source, previewVersion(remote), delta)
                return CollectionReply(200, Json.encodeToString(Message(Protocol.V1, changes)))
            }
        }
        suspend fun refresh() = cache.refresh(peer, transport, source, ids.toList(), previewChanges = true)
        refresh()
        delta = emptyMap()
        refresh()
        assertEquals(2, checks)
        assertEquals(listOf("a"), data.requests)
        root.listFiles().orEmpty().single { it.extension == "jpg" }.writeBytes(byteArrayOf(1))
        refresh()
        assertEquals(listOf("a", "a"), data.requests)
        remote = data.hashes.filterKeys { it == "b" }
        delta = mapOf("a" to null, "b" to remote.getValue("b"))
        refresh()
        assertNull(cache.observe(source, "a").first())
        assertNotNull(cache.observe(source, "b").first())
        assertEquals(listOf("a", "a", "b"), data.requests)
    }

    @Test fun unknownVersionFallsBackToTheBoundedIndex() = runBlocking {
        val data = Previews(source, mapOf("a" to jpeg(Color.RED)))
        val cache = CollectionArtwork(root)
        val transport = object : CollectionTransport by data {
            override fun request(
                path: String,
                credential: String?,
                data: String?,
                readTimeoutMillis: Int,
                responseLimit: Int
            ): CollectionReply {
                if (path.endsWith("/changes")) {
                    val changes = PreviewChanges(source, "0".repeat(64), null)
                    return CollectionReply(200, Json.encodeToString(Message(Protocol.V1, changes)))
                }
                return fallback.request(path, credential, data, readTimeoutMillis, responseLimit)
            }

            private val fallback = data
        }
        cache.refresh(peer, transport, source, listOf("a"), previewChanges = true)
        assertNotNull(cache.observe(source, "a").first())
    }

    @Test fun resumeOnlyMissingContentAndReuseItAcrossPrintings() = runBlocking {
        val first = jpeg(Color.GREEN)
        val second = jpeg(Color.BLUE)
        val transport = Previews(source, mapOf("a" to first, "b" to second, "c" to first))
        val ids = listOf("a", "b", "c", "missing")
        val cache = CollectionArtwork(root)
        transport.interrupt = "b"
        assertThrows(CollectionPairingFailure::class.java) {
            runBlocking { cache.refresh(peer, transport, source, ids) }
        }
        assertNotNull(cache.observe(source, "a").first())
        assertNull(cache.observe(source, "b").first())
        transport.interrupt = null
        val reopened = CollectionArtwork(root)
        reopened.refresh(peer, transport, source, ids)
        reopened.refresh(peer, transport, source, ids)
        assertEquals(listOf("a", "b", "b"), transport.requests)
        assertNotNull(reopened.observe(source, "c").first())
        assertNull(reopened.observe(source, "missing").first())
        assertNull(reopened.observe(source.copy(collectionId = UUID.randomUUID()), "a").first())
        assertNull(reopened.observe(source.copy(generation = UUID.randomUUID()), "b").first())
        reopened.clear()
        assertNull(reopened.observe(source, "a").first())
    }

    @Test fun refreshRetiresUnownedLinksAndRepairsChangedContent() = runBlocking {
        val cache = CollectionArtwork(root)
        val data = jpeg(Color.BLUE)
        val transport = Previews(source, mapOf("a" to data, "b" to data))
        cache.refresh(peer, transport, source, listOf("a", "b"))
        cache.refresh(peer, transport, source, listOf("b"))
        assertNull(cache.observe(source, "a").first())
        assertNotNull(cache.observe(source, "b").first())
        assertEquals(listOf("a"), transport.requests)
        val jpeg = root.listFiles().orEmpty().single { it.extension == "jpg" }
        jpeg.writeBytes(ByteArray(data.size))
        assertTrue(jpeg.setLastModified(1000000))
        cache.refresh(peer, transport, source, listOf("b"))
        assertEquals(listOf("a", "b"), transport.requests)
        assertNotNull(cache.observe(source, "b").first())
        cache.refresh(peer, transport, source, emptyList())
        assertEquals(0L, cache.sizeBytes.first())
    }

    @Test fun budgetKeepsRecentlyViewedSharedFilesAndEvictsOlderPreviews() = runBlocking {
        val recent = jpeg(Color.BLUE)
        val old = jpeg(Color.GREEN)
        val transport = Previews(source, mapOf("a" to old, "b" to recent, "c" to recent))
        val ids = transport.images.keys.toList()
        val cache = CollectionArtwork(root)
        cache.refresh(peer, transport, source, ids)
        root.listFiles().orEmpty().filter { it.extension == "jpg" }.forEach {
            assertTrue(it.setLastModified(1000000))
        }
        assertNotNull(cache.observe(source, "c").first())
        val budget = recent.size + 128L
        val reopened = CollectionArtwork(root, budget)
        reopened.refresh(peer, transport, source, ids)
        assertEquals(budget, reopened.sizeBytes.first())
        assertNull(reopened.observe(source, "a").first())
        assertNotNull(reopened.observe(source, "b").first())
        assertNotNull(reopened.observe(source, "c").first())
        assertEquals(listOf("a", "b"), transport.requests)
    }

    @Test fun cacheUsageCountsSharedPreviewsOnceAndResetsAfterClear() = runBlocking {
        val cache = CollectionArtwork(root)
        assertEquals(0L, cache.sizeBytes.first())
        val image = jpeg(Color.BLUE)
        val transport = Previews(source, mapOf("a" to image, "b" to image))
        cache.refresh(peer, transport, source, listOf("a", "b"))
        val usage = cache.sizeBytes.first()
        assertTrue(usage in image.size.toLong() until 2L * image.size)
        cache.clear()
        assertEquals(0L, cache.sizeBytes.first())
    }

    @Test fun corruptOrOversizedPreviewDoesNotHideTheNextCard() = runBlocking {
        val cache = CollectionArtwork(root)
        val data = mapOf("bad" to jpeg(Color.RED), "large" to ByteArray(524289), "ok" to jpeg(Color.GRAY))
        val transport = Previews(source, data)
        transport.corrupt = "bad"
        cache.refresh(peer, transport, source, data.keys.toList())
        assertNull(cache.observe(source, "bad").first())
        assertNull(cache.observe(source, "large").first())
        assertNotNull(cache.observe(source, "ok").first())
    }

    @Test fun offlineZoomTracksTheExactGalleryImageAndUsesTheSameBudget() = runBlocking {
        val small = jpeg(Color.GREEN)
        val large = jpeg(Color.BLUE, 672, 936)
        val previews = Previews(source, mapOf("a" to small))
        var downloads = 0
        val transport = object : CollectionTransport by previews {
            override fun download(
                path: String,
                credential: String,
                gzip: Boolean,
                read: (InputStream) -> ByteArray
            ): ByteArray {
                if (!path.startsWith("/collection/v1/zoom/")) return previews.download(path, credential, gzip, read)
                assertEquals("/collection/v1/zoom/a/${small.sha256()}", path)
                downloads++
                return large.inputStream().use(read)
            }
        }
        val cache = CollectionArtwork(root)
        cache.refresh(peer, transport, source, listOf("a"))
        assertNull(cache.observe(source, "a", zoom = true).first())
        repeat(2) { cache.refresh(peer, transport, source, listOf("a"), zoom = true) }
        assertEquals(1, downloads)
        val offline = CollectionArtwork(root)
        assertEquals(936, offline.observe(source, "a", zoom = true).first()?.height)
        assertEquals(56, offline.observe(source, "a").first()?.height)
        val limited = CollectionArtwork(root, small.size + 64L)
        limited.refresh(peer, transport, source, listOf("a"), zoom = true)
        assertNull(limited.observe(source, "a", zoom = true).first())
        assertNotNull(limited.observe(source, "a").first())
        cache.refresh(peer, transport, source, listOf("a"), zoom = true)
        cache.refresh(peer, Previews(source, mapOf("a" to jpeg(Color.RED))), source, listOf("a"))
        assertNull(cache.observe(source, "a", zoom = true).first())
        cache.clear()
        assertEquals(0L, cache.sizeBytes.first())
    }

    @Test fun referenceArtAndConnectionControlsAreLocalized() {
        val labels = listOf(
            R.string.art_reference,
            R.string.collection_manual_address,
            R.string.collection_network_denied
        )
        for (id in labels) {
            val names = listOf(UiLanguage.English, UiLanguage.German, UiLanguage.Russian).map {
                UiLocalization.localizedContext(context, it).getString(id)
            }
            assertEquals(3, names.distinct().size)
            assertNotEquals("", names.first())
        }
    }

    private class Previews(val source: Source, val images: Map<String, ByteArray>) : CollectionTransport {
        var interrupt: String? = null
        var corrupt: String? = null
        val requests = mutableListOf<String>()
        val hashes = images.mapValues { MessageDigest.getInstance("SHA-256").digest(it.value).toHexString() }

        override fun request(
            path: String,
            credential: String?,
            data: String?,
            readTimeoutMillis: Int,
            responseLimit: Int
        ): CollectionReply {
            check(path == "/collection/v1/previews" && credential != null)
            return CollectionReply(200, Json.encodeToString(Message(Protocol.V1, PreviewIndex(source, hashes))))
        }

        override fun download(
            path: String,
            credential: String,
            gzip: Boolean,
            read: (InputStream) -> ByteArray
        ): ByteArray {
            val id = path.substringBeforeLast('/').substringAfterLast('/')
            check(path == "/collection/v1/previews/$id/${hashes[id]}")
            requests.add(id)
            if (id == interrupt) throw CollectionPairingFailure(PairingProblem.UNREACHABLE)
            val bytes = if (id == corrupt) byteArrayOf(1) else images.getValue(id)
            return bytes.inputStream().use(read)
        }
    }
}
