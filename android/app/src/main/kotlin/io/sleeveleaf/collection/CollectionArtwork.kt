package io.sleeveleaf.collection

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.AtomicFile
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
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

internal fun ByteArray.sha256() = MessageDigest.getInstance("SHA-256").digest(this).toHexString()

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

private fun decodePreview(bytes: ByteArray, zoom: Boolean = false): Bitmap? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    val limit = if (zoom) 936 else 360
    if (bounds.outWidth !in 1..limit || bounds.outHeight !in 1..limit || bounds.outMimeType != "image/jpeg") return null
    if (zoom && maxOf(bounds.outWidth, bounds.outHeight) <= 360) return null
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
                    val id = file.name.substringBefore('.')
                    val hash = if (file.absoluteFile.parentFile == current && id in ids &&
                        (file.name == id || file.extension == lookup(source, id))
                    ) {
                        linkedHash(file)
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
            // Evict full-screen images before the small previews the gallery relies on.
            val (zoom, gallery) = active.partition { file ->
                links[file.nameWithoutExtension].orEmpty().all { it.extension.isNotEmpty() }
            }
            orphans + zoom.sortedBy { it.lastModified() } + gallery.sortedBy { it.lastModified() }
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
        return linkedHash(link(source, id))
    }

    private fun linkedHash(file: File): String? = try {
        file.readText().takeIf { digest.matches(it) && image(it).isFile }
    } catch (_: IOException) {
        null
    }

    fun observe(source: Source, id: String, zoom: Boolean = false) = changes.map {
        val base = lookup(source, id)
        if (zoom && base != null) linkedHash(link(source, "$id.$base")) else base
    }.distinctUntilChanged().map { hash ->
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
        decodePreview(bytes, zoom)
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
        previewChanges: Boolean = false,
        zoom: Boolean = false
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
            if (replaced) used = trim(source, owned)
            remote = if (previewChanges) updated ?: PreviewIndex(source, received) else null
        }
        if (zoom) refreshZoom(transport, token, source, owned, used)
    }

    // Gallery images always finish first. A zoom link is valid only for this
    // printing in this snapshot generation and this exact gallery digest.
    private suspend fun refreshZoom(
        transport: CollectionTransport,
        token: String,
        source: Source,
        owned: Set<String>,
        used: Long
    ) {
        var remaining = budget - used
        for (id in owned) {
            currentCoroutineContext().ensureActive()
            if (remaining <= 64) break
            val base = lookup(source, id) ?: continue
            val target = link(source, "$id.$base")
            val previous = linkedHash(target)
            if (previous != null && reusable(previous)) continue
            val bytes = try {
                transport.download("/collection/v1/zoom/$id/$base", token) { it.readBounded(IMAGE_LIMIT) }
            } catch (failure: CollectionPairingFailure) {
                if (failure.problem == PairingProblem.INCOMPATIBLE) continue
                throw failure
            }
            val decoded = decodePreview(bytes, zoom = true) ?: continue
            decoded.recycle()
            val hash = bytes.sha256()
            val image = image(hash)
            val added = bytes.size - image.length() + if (previous == null) 64 else 0
            if (added > remaining) break
            writes.withLock {
                currentCoroutineContext().ensureActive()
                if (lookup(source, id) != base) return@withLock
                if (!reusable(hash)) image.replace(bytes)
                verified[hash] = image.stamp()
                target.replace(hash.encodeToByteArray())
                remaining -= added
                changes.update { it + 1 }
            }
        }
    }
}

@Composable
internal fun CardPreview(cache: CollectionArtwork, source: Source, position: Position, large: Boolean = false) {
    CachedPreview(
        cache,
        source,
        position.key.printingId,
        position.collectorNumber,
        position.referenceArt,
        large,
        allowZoom = true
    )
}

@Composable
internal fun CachedPreview(
    cache: CollectionArtwork,
    source: Source,
    id: String,
    number: String?,
    reference: Boolean,
    large: Boolean = false,
    allowZoom: Boolean = false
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
            var enlarged by rememberSaveable { mutableStateOf(false) }
            val zoom = if (allowZoom) {
                Modifier.clickable(onClickLabel = stringResource(R.string.art_zoom)) { enlarged = true }
            } else {
                Modifier
            }
            if (enlarged) {
                FullScreenArt(cache, source, id, art, reference) { enlarged = false }
            }
            Image(
                art.asImageBitmap(),
                contentDescription = if (reference) stringResource(R.string.art_reference) else null,
                modifier = modifier.then(zoom)
            )
        }
    }
}

@Composable
private fun FullScreenArt(
    cache: CollectionArtwork,
    source: Source,
    id: String,
    fallback: Bitmap,
    reference: Boolean,
    close: () -> Unit
) {
    val detail by produceState<Bitmap?>(null, cache, source, id) {
        withContext(Dispatchers.IO) {
            cache.observe(source, id, zoom = true).collect { value = it }
        }
    }
    val image = detail ?: fallback
    Dialog(
        onDismissRequest = close,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)
    ) {
        Box(Modifier.fillMaxSize().background(Color.Black).systemBarsPadding()) {
            var scale by remember { mutableFloatStateOf(1f) }
            var offset by remember { mutableStateOf(Offset.Zero) }
            val ratio = image.width.toFloat() / image.height
            Image(
                bitmap = image.asImageBitmap(),
                contentDescription = stringResource(if (reference) R.string.art_reference else R.string.art_zoom),
                contentScale = ContentScale.Fit,
                filterQuality = FilterQuality.High,
                modifier = Modifier.fillMaxSize()
                    .pointerInput(ratio) {
                        val width = minOf(size.width.toFloat(), size.height * ratio)
                        val height = width / ratio
                        detectTransformGestures { center, pan, factor, _ ->
                            val next = (scale * factor).coerceIn(1f, 4f)
                            val focus = center - Offset(size.width / 2f, size.height / 2f)
                            val moved = focus + (offset - focus) * (next / scale) + pan
                            val x = ((width * next - size.width) / 2).coerceAtLeast(0f)
                            val y = ((height * next - size.height) / 2).coerceAtLeast(0f)
                            offset = Offset(moved.x.coerceIn(-x, x), moved.y.coerceIn(-y, y))
                            scale = next
                        }
                    }
                    .pointerInput(ratio) {
                        detectTapGestures(
                            onDoubleTap = {
                                scale = if (scale > 1f) 1f else 2f
                                offset = Offset.Zero
                            },
                            onTap = { point ->
                                val width = minOf(size.width.toFloat(), size.height * ratio) * scale
                                val delta = point - Offset(size.width / 2f, size.height / 2f) - offset
                                if (kotlin.math.abs(delta.x) > width / 2 ||
                                    kotlin.math.abs(delta.y) > width / ratio / 2
                                ) {
                                    close()
                                }
                            }
                        )
                    }
                    .graphicsLayer {
                        scaleX = scale
                        scaleY = scale
                        translationX = offset.x
                        translationY = offset.y
                    }
            )
            IconButton(
                onClick = close,
                modifier = Modifier.align(
                    Alignment.TopEnd
                ).padding(8.dp).background(Color.Black.copy(alpha = 0.65f), CircleShape)
            ) {
                Icon(painterResource(R.drawable.art_close), stringResource(R.string.art_close), tint = Color.White)
            }
        }
    }
}
