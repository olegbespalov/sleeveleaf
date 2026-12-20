package io.sleeveleaf.collection

import java.util.UUID
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flow
import kotlinx.serialization.Serializable

// A tile can represent several inventory keys. Edits always target an individual key.
@Serializable
internal data class Variant(val groupId: String, val language: String, val finish: Finish)

internal data class GalleryRow(val variant: Variant, val positions: List<Position>)

// Each collector owns a single query's rows, including the lookahead row.
// A local edit or snapshot change can move any tile, so refresh the window
// in one read instead of combining pages from different inventory versions.
internal fun galleryWindow(
    changes: Flow<Long>,
    limits: Flow<Int>,
    read: suspend (offset: Int, limit: Int) -> List<GalleryRow>
): Flow<List<GalleryRow>> = flow {
    var version: Long? = null
    var rows = emptyList<GalleryRow>()
    combine(changes, limits, ::Pair).distinctUntilChanged().collect { (current, limit) ->
        require(limit > 0)
        rows = if (current != version || limit < rows.size) {
            read(0, limit)
        } else {
            rows + read(rows.size, limit - rows.size)
        }
        version = current
        emit(rows)
    }
}

internal data class ConfirmedSnapshot(val source: Source, val snapshotId: String, val syncedAtMillis: Long)

@Serializable
internal data class PendingEdit(
    val edit: Edit,
    val original: Position?,
    val sent: Boolean = false,
    val outcome: Outcome? = null,
    // A follow-up never mutates the request that may already be committed.
    val laterQuantity: Int? = null,
    val current: Position? = null,
    // A restore reply alone does not provide a new baseline for review.
    val awaitingSnapshot: Boolean = false,
    // Local display order only. Never send it as a timestamp or a revision.
    val localAddition: Long? = null
)

/** Local reads of the last successful transfer. No method opens a network connection. */
internal interface ConfirmedCollectionRepository {
    val confirmed: Flow<ConfirmedSnapshot?>
    val galleryOptions: Flow<GalleryOptions>

    val decks: Flow<Map<String, String>>

    fun activity(limit: Int): Flow<List<ActivityRecord>>

    fun deckOptions(deck: String): Flow<GalleryOptions>

    fun related(groups: List<String>): Flow<List<GalleryRow>>

    val navigation: Flow<List<NavCard>>

    fun albumOptions(code: String): Flow<GalleryOptions>

    fun gallery(query: GalleryQuery, offset: Int, limit: Int): Flow<List<GalleryRow>>

    fun pagedGallery(query: GalleryQuery, limits: Flow<Int>): Flow<List<GalleryRow>>

    fun details(variant: Variant): Flow<GalleryRow?>

    fun position(key: PositionKey): Flow<Position?>

    /** Null until the first offline snapshot. Scanner drafts never enter these totals. */
    fun ownedAt(set: String, number: String): Flow<List<Position>?>

    /**
     * The caller supplies the source observed through the authenticated /source route.
     * Chunks are uncompressed and in manifest order.
     */
    suspend fun install(expectedSource: Source, manifest: ByteArray, chunks: Flow<ByteArray>)

    /** Record a verified no-change transfer if this snapshot is still active. */
    suspend fun markSynced(source: Source, snapshotId: String): Boolean
}

/** Local reads include pending changes over the confirmed snapshot. */
internal interface CollectionRepository : ConfirmedCollectionRepository {
    val pending: Flow<List<PendingEdit>>

    /** Refuse to remove the active baseline while it still has unsettled edits. */
    suspend fun clearLocalCopy(): Boolean

    suspend fun hasUnconfirmedAddition(source: Source): Boolean

    suspend fun previewIds(): List<String>

    suspend fun enqueue(edit: Edit)

    /** Apply repeated taps to the latest local value inside the write transaction. */
    suspend fun adjust(source: Source, position: Position, delta: Int)

    suspend fun cancelUnsent(operationId: UUID)

    /** A null replacement accepts the desktop value. Revised edits use a fresh operation ID. */
    suspend fun resolve(operationId: UUID, replacement: Edit?)

    /** Freeze new edits only for the active snapshot. Other sources can retry frozen requests only. */
    suspend fun nextForDelivery(source: Source): Edit?

    suspend fun recordReply(source: Source, reply: EditReply)
}

/** Call inside staging. Never publish staged rows unless this returns normally. */
internal suspend fun Manifest.stage(
    chunksInOrder: Flow<ByteArray>,
    history: suspend (List<ActivityRecord>) -> Unit = {},
    write: suspend (List<Position>) -> Unit
) {
    validate()
    val seen = HashSet<PositionKey>()
    val descriptors = transfers
    var index = 0
    var lastBatch = Long.MAX_VALUE
    var date: String? = null
    chunksInOrder.collect { bytes ->
        require(index < descriptors.size)
        val chunk = descriptors[index++]
        if (index > chunks.size) {
            val records = chunk.records<ActivityRecord>(bytes)
            for (record in records) {
                require(record.id in 1 until lastBatch && record.positions > 0)
                require(record.counts.copies > 0 && record.counts.foils in 0..record.counts.copies)
                lastBatch = record.id
            }
            history(records)
        } else {
            val rows = chunk.decode(bytes)
            for (row in rows) {
                require(seen.add(row.key)) { "Duplicate inventory position" }
                val details = row.details ?: continue
                require(library != null && details.decks.all { it in library.decks })
                require(row.inDeck == details.decks.isNotEmpty())
                details.quote?.let {
                    require(it.cents >= 0 && it.date.isNotBlank() && it.market == library.market)
                    require(date == null || date == it.date)
                    date = it.date
                    if (it.market == "cardmarket") {
                        require(it.currency == "EUR" && row.key.finish != Finish.ETCHED)
                    } else {
                        require(it.currency == "USD")
                    }
                }
            }
            write(rows)
        }
    }
    require(index == descriptors.size)
}
