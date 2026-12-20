package io.sleeveleaf.collection

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.AtomicFile
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import io.sleeveleaf.scanner.R
import java.io.File
import java.io.IOException
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.transform
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

private val safeId = Regex("[a-zA-Z0-9_-]{1,80}")
private val digest = Regex("[a-f0-9]{64}")
private const val IMAGE_LIMIT = 512 * 1024

@Serializable
private data class PreviewQuery(val source: Source, val ids: List<String>)

@Serializable
internal data class PreviewIndex(val source: Source, val hashes: Map<String, String>)

@Serializable
internal data class PreviewCheck(val source: Source, val base: String)

@Serializable
internal data class PreviewChanges(val source: Source, val version: String, val changes: Map<String, String?>?)

internal fun previewVersion(hashes: Map<String, String>): String {
    val sha = MessageDigest.getInstance("SHA-256")
    for ((id, hash) in hashes.toSortedMap()) sha.update("$id:$hash\n".encodeToByteArray())
    return sha.digest().toHexString()
}

private fun ByteArray.sha256() = MessageDigest.getInstance("SHA-256").digest(this).toHexString()

private fun File.replace(bytes: ByteArray) {
    val target = AtomicFile(this)
    val output = target.startWrite()
    try {
        output.write(bytes)
        target.finishWrite(output)
    } catch (error: IOException) {
        target.failWrite(output)
        throw error
    }
}

private fun decodePreview(bytes: ByteArray): Bitmap? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    if (bounds.outWidth !in 1..360 || bounds.outHeight !in 1..360 || bounds.outMimeType != "image/jpeg") return null
    return BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
}

internal class CollectionArtwork(private val root: File, private val budget: Long = 256L * 1024 * 1024) {
    private data class Stamp(val length: Long, val modified: Long)
    private fun File.stamp() = Stamp(length(), lastModified())
    private val verified = ConcurrentHashMap<String, Stamp>()
    private val writes = Mutex()
    private var remote: PreviewIndex? = null
    private val changes = MutableStateFlow(0L)

    // Count each shared JPEG once, plus its per-printing links. Limit rescans during large syncs.
    val sizeBytes = changes.transform {
        emit(root.walkTopDown().filter { it.isFile }.sumOf { it.length() })
        delay(1000)
    }.distinctUntilChanged().flowOn(Dispatchers.IO)

    private fun link(source: Source, id: String) = File(root, "${source.collectionId}/${source.generation}/$id")

    private fun image(hash: String) = File(root, "$hash.jpg")

    private fun cached(hash: String): ByteArray? {
        val file = image(hash)
        if (file.length() !in 1..IMAGE_LIMIT.toLong()) return null
        return try {
            file.readBytes().takeIf { it.sha256() == hash }
        } catch (_: IOException) {
            null
        }
    }

    private fun reusable(hash: String): Boolean {
        val stamp = image(hash).stamp()
        if (stamp.length !in 1..IMAGE_LIMIT.toLong()) return false
        if (verified[hash] == stamp) return true
        if (cached(hash) == null) return false
        verified[hash] = stamp
        return true
    }

    // Drop obsolete links first. Shared images are charged and evicted once,
    // together with all links pointing to them. Never touch the scanner outbox.
    private fun trim(source: Source, ids: Set<String>): Long {
        val current = link(source, "").absoluteFile
        val links = mutableMapOf<String, MutableList<File>>()
        val files = mutableListOf<File>()
        var removed = false
        for (file in root.walkBottomUp()) {
            when {
                file.isDirectory -> if (file != root) file.delete()
                file.parentFile == root && file.extension == "jpg" -> files.add(file)
                else -> {
                    val hash = if (file.absoluteFile.parentFile == current && file.name in ids) {
                        lookup(source, file.name)
                    } else {
                        null
                    }
                    if (hash == null) {
                        removed = file.delete() || removed
                    } else {
                        links.getOrPut(hash) { mutableListOf() }.add(file)
                    }
                }
            }
        }
        var used = files.sumOf { it.length() } + links.values.sumOf { it.size * 64L }
        // Orphans go first even when a recently removed printing was viewed last.
        val (orphans, active) = files.partition { it.nameWithoutExtension !in links }
        val candidates = if (used > budget) {
            orphans + active.map { it to it.lastModified() }.sortedBy { it.second }.map { it.first }
        } else {
            orphans
        }
        for (file in candidates) {
            val hash = file.nameWithoutExtension
            val references = links[hash].orEmpty()
            if (references.isNotEmpty() && used <= budget) continue
            val size = file.length()
            if (file.delete()) {
                removed = true
                verified.remove(hash)
                used -= size
                for (ref in references) if (ref.delete()) used -= 64
            }
        }
        if (removed) changes.update { it + 1 }
        return used
    }

    private fun lookup(source: Source, id: String): String? {
        if (!safeId.matches(id)) return null
        return try {
            link(source, id).readText().takeIf { digest.matches(it) && image(it).isFile }
        } catch (_: IOException) {
            null
        }
    }

    fun observe(source: Source, id: String) = changes.map { lookup(source, id) }
        .distinctUntilChanged().map { hash ->
            if (hash == null) return@map null
            val file = image(hash)
            val bytes = cached(hash)
            if (bytes == null) {
                verified.remove(hash)
                return@map null
            }
            val now = System.currentTimeMillis()
            if (now - file.lastModified() > 60_000) file.setLastModified(now)
            verified[hash] = file.stamp()
            decodePreview(bytes)
        }

    suspend fun clear() = withContext(Dispatchers.IO) {
        writes.withLock {
            if (root.exists() && !root.deleteRecursively()) throw IOException("Preview cache")
            verified.clear()
            remote = null
            changes.update { it + 1 }
        }
    }

    private suspend fun changedIndex(
        transport: CollectionTransport,
        token: String,
        source: Source,
        owned: Set<String>
    ): PreviewIndex? {
        // Keep the last complete remote index even when some JPEGs were evicted.
        // On restart the surviving links can also identify an unchanged version.
        val known = writes.withLock { remote?.takeIf { it.source == source }?.hashes } ?: buildMap {
            for (id in owned) {
                currentCoroutineContext().ensureActive()
                lookup(source, id)?.let { put(id, it) }
            }
        }
        val check = PreviewCheck(source, previewVersion(known))
        val response = transport.request(
            "/collection/v1/previews/changes",
            token,
            Json.encodeToString(Message(Protocol.V1, check)),
            readTimeoutMillis = 60_000,
            responseLimit = MAX_CHUNK_BYTES
        ).decode<PreviewChanges>(PairingProblem.REVOKED)
        require(response.source == source)
        val delta = response.changes ?: return null
        require(delta.size <= 4096)
        val next = known.toMutableMap()
        for ((id, hash) in delta) {
            require(safeId.matches(id))
            if (hash == null) {
                next.remove(id)
            } else {
                require(digest.matches(hash))
                next[id] = hash
            }
        }
        if (next.keys.any { it !in owned } || previewVersion(next) != response.version) return null
        return PreviewIndex(source, next)
    }

    suspend fun refresh(
        peer: SavedCollectionPairing,
        transport: CollectionTransport,
        source: Source,
        printings: List<String>,
        previewChanges: Boolean = false
    ) {
        require(peer.grant.source.collectionId == source.collectionId)
        val token = peer.grant.credential
        val owned = printings.filter(safeId::matches).toSet()
        var used = writes.withLock { trim(source, owned) }
        if (owned.isEmpty()) {
            writes.withLock { remote = null }
            return
        }
        val updated = if (previewChanges) changedIndex(transport, token, source, owned) else null
        val received = mutableMapOf<String, String>()
        var full = false
        var replaced = false
        for (ids in owned.chunked(40)) {
            currentCoroutineContext().ensureActive()
            val index = updated ?: transport.request(
                "/collection/v1/previews",
                token,
                Json.encodeToString(Message(Protocol.V1, PreviewQuery(source, ids))),
                responseLimit = 8192
            ).decode<PreviewIndex>(PairingProblem.REVOKED)
            require(index.source == source)
            for (id in ids) {
                currentCoroutineContext().ensureActive()
                val hash = index.hashes[id]?.takeIf(digest::matches)
                if (hash == null) {
                    if (updated != null && link(source, id).exists()) {
                        writes.withLock {
                            currentCoroutineContext().ensureActive()
                            if (link(source, id).delete()) {
                                replaced = true
                                changes.update { it + 1 }
                            }
                        }
                    }
                    continue
                }
                if (previewChanges && updated == null) received[id] = hash
                try {
                    val previous = lookup(source, id)
                    val bytes = if (!reusable(hash)) {
                        if (previous == null && (full || used >= budget)) continue
                        val raw = transport.download("/collection/v1/previews/$id/$hash", token) {
                            it.readBounded(IMAGE_LIMIT)
                        }
                        if (raw.sha256() != hash) continue
                        val preview = decodePreview(raw) ?: continue
                        preview.recycle()
                        raw
                    } else {
                        if (previous == hash) continue
                        null
                    }
                    writes.withLock {
                        currentCoroutineContext().ensureActive()
                        if (bytes != null) {
                            val file = image(hash)
                            used += bytes.size - file.length()
                            file.replace(bytes)
                            verified[hash] = file.stamp()
                        }
                        link(source, id).replace(hash.encodeToByteArray())
                        if (previous == null) used += 64
                        if (previous != null && previous != hash) replaced = true
                        if (used > budget) {
                            full = true
                            used = trim(source, owned)
                        }
                        changes.update { it + 1 }
                    }
                } catch (failure: CollectionPairingFailure) {
                    // A preview can disappear between the index and the request.
                    if (failure.problem != PairingProblem.INCOMPATIBLE) throw failure
                } catch (_: IOException) {
                    // A full cache must not invalidate the confirmed collection.
                    return
                }
            }
        }
        writes.withLock {
            currentCoroutineContext().ensureActive()
            if (replaced) trim(source, owned)
            remote = if (previewChanges) updated ?: PreviewIndex(source, received) else null
        }
    }
}

@Composable
internal fun CardPreview(cache: CollectionArtwork, source: Source, position: Position, large: Boolean = false) {
    CachedPreview(cache, source, position.key.printingId, position.collectorNumber, position.referenceArt, large)
}

@Composable
internal fun CachedPreview(
    cache: CollectionArtwork,
    source: Source,
    id: String,
    number: String?,
    reference: Boolean,
    large: Boolean = false
) {
    key(source, id) {
        val bitmap by produceState<Bitmap?>(null, cache) {
            withContext(Dispatchers.IO) { cache.observe(source, id).collect { value = it } }
        }
        val shape = RoundedCornerShape(if (large) 10.dp else 5.dp)
        val modifier = Modifier.width(if (large) 180.dp else 60.dp).aspectRatio(0.715f).clip(shape)
        val art = bitmap
        if (art == null) {
            Box(modifier.background(MaterialTheme.colorScheme.surfaceVariant), contentAlignment = Alignment.Center) {
                Text(number ?: "◇", maxLines = 1, style = MaterialTheme.typography.labelMedium)
            }
        } else {
            var enlarged by remember { mutableStateOf(false) }
            val zoom = if (large) {
                Modifier.clickable(onClickLabel = stringResource(R.string.art_zoom)) { enlarged = true }
            } else {
                Modifier
            }
            if (enlarged) {
                Dialog(onDismissRequest = { enlarged = false }) {
                    Column(Modifier.background(MaterialTheme.colorScheme.surface)) {
                        Image(art.asImageBitmap(), stringResource(R.string.art_zoom), Modifier.fillMaxWidth())
                        TextButton(onClick = { enlarged = false }) { Text(stringResource(R.string.art_close)) }
                    }
                }
            }
            Image(
                art.asImageBitmap(),
                contentDescription = if (reference) stringResource(R.string.art_reference) else null,
                modifier = modifier.then(zoom)
            )
        }
    }
}
