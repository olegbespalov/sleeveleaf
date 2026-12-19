package io.sleeveleaf.collection

import java.util.UUID
import kotlinx.coroutines.flow.Flow

internal data class GalleryQuery(
    val search: String = "",
    val set: String? = null,
    val language: String? = null,
    val foilsOnly: Boolean = false
)

// A tile can represent several inventory keys. Edits always target an individual key.
internal data class Variant(val groupId: String, val language: String, val finish: Finish)

internal data class GalleryRow(val variant: Variant, val positions: List<Position>)

internal data class GalleryOptions(val sets: List<String>, val languages: List<String>)

internal data class ConfirmedSnapshot(val source: Source, val snapshotId: String, val syncedAtMillis: Long)

internal data class PendingEdit(val edit: Edit, val original: Position?, val sent: Boolean, val outcome: Outcome?)

/** Local reads of the last successful transfer. No method opens a network connection. */
internal interface ConfirmedCollectionRepository {
    val confirmed: Flow<ConfirmedSnapshot?>
    val galleryOptions: Flow<GalleryOptions>

    fun gallery(query: GalleryQuery, offset: Int, limit: Int): Flow<List<GalleryRow>>

    fun details(variant: Variant): Flow<GalleryRow?>

    fun position(key: PositionKey): Flow<Position?>

    /**
     * The caller supplies the source observed through the authenticated /source route.
     * Chunks are uncompressed and in manifest order.
     */
    suspend fun install(expectedSource: Source, manifest: ByteArray, chunks: Flow<ByteArray>)

    /** Record a verified no-change transfer if this snapshot is still active. */
    suspend fun markSynced(source: Source, snapshotId: String): Boolean
}

/** Once edits are enabled, local reads include pending changes over the confirmed snapshot. */
internal interface CollectionRepository : ConfirmedCollectionRepository {
    val pending: Flow<List<PendingEdit>>

    suspend fun enqueue(edit: Edit)

    suspend fun cancelUnsent(operationId: UUID)

    /** A null replacement accepts the desktop value. Revised edits use a fresh operation ID. */
    suspend fun resolve(operationId: UUID, replacement: Edit?)

    /** Persist the frozen request before handing it to the network client. */
    suspend fun nextForDelivery(source: Source): Edit?

    suspend fun recordReply(source: Source, reply: EditReply)
}

/** Call inside staging. Never publish staged rows unless this returns normally. */
internal suspend fun Manifest.stage(chunksInOrder: Flow<ByteArray>, write: suspend (List<Position>) -> Unit) {
    validate()
    val seen = HashSet<PositionKey>()
    var index = 0
    chunksInOrder.collect { bytes ->
        require(index < chunks.size)
        val rows = chunks[index++].decode(bytes)
        for (row in rows) require(seen.add(row.key)) { "Duplicate inventory position" }
        write(rows)
    }
    require(index == chunks.size)
}
