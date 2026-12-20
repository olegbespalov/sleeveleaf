package io.sleeveleaf.collection

import android.content.ContentValues
import android.database.sqlite.SQLiteDatabase
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json

// Slots 0 and 1 belong to the importer. Slot 2 is a derived projection of the
// active collection's edits. Removals mask a row without inserting a replacement.
private const val OVERLAY = 2
private const val ACTIVE_COLLECTION = "(SELECT collection_id FROM confirmed_snapshot)"

internal fun SQLiteDatabase.createEditQueue() {
    execSQL(
        """CREATE TABLE IF NOT EXISTS collection_edit (
            id TEXT PRIMARY KEY, collection_id TEXT NOT NULL, printing_id TEXT NOT NULL,
            language TEXT NOT NULL, finish TEXT NOT NULL, masks INTEGER NOT NULL,
            deliver INTEGER NOT NULL, payload TEXT NOT NULL
        )"""
    )
    execSQL("CREATE INDEX IF NOT EXISTS collection_numbers ON collection_position(slot, set_code, sort_number)")
    execSQL("CREATE INDEX IF NOT EXISTS edit_target ON collection_edit(collection_id, printing_id, language, finish)")
    execSQL(
        """CREATE VIEW IF NOT EXISTS visible_position AS
            SELECT * FROM collection_position p WHERE slot = $ACTIVE_SLOT AND NOT EXISTS (
                SELECT 1 FROM collection_edit e WHERE collection_id = $ACTIVE_COLLECTION AND masks = 1
                AND e.printing_id = p.printing_id AND e.language = p.language AND e.finish = p.finish
            )
            UNION ALL SELECT * FROM collection_position WHERE slot = $OVERLAY"""
    )
}

internal fun SQLiteDatabase.activeEdits(): List<PendingEdit> =
    rawQuery("SELECT payload FROM collection_edit WHERE collection_id = $ACTIVE_COLLECTION ORDER BY rowid", null)
        .use { rows ->
            buildList {
                while (rows.moveToNext()) add(Json.decodeFromString<PendingEdit>(rows.getString(0)))
            }
        }

private fun SQLiteDatabase.source(): Source? =
    rawQuery("SELECT collection_id, generation FROM confirmed_snapshot", null).use {
        if (!it.moveToFirst()) return null
        Source(UUID.fromString(it.getString(0)), UUID.fromString(it.getString(1)))
    }

private fun PositionKey.args() = arrayOf(printingId, language, finish.name)

private const val KEY = "printing_id = ? AND language = ? AND finish = ?"

private fun SQLiteDatabase.baseline(key: PositionKey): Position? =
    rawQuery("SELECT payload FROM collection_position WHERE slot = $ACTIVE_SLOT AND $KEY", key.args()).use {
        if (it.moveToFirst()) Json.decodeFromString<Position>(it.getString(0)) else null
    }

private fun SQLiteDatabase.lookup(where: String, args: Array<String>? = null): PendingEdit? = rawQuery(
    "SELECT payload FROM collection_edit WHERE collection_id = $ACTIVE_COLLECTION AND $where ORDER BY rowid LIMIT 1",
    args
).use { if (it.moveToFirst()) Json.decodeFromString<PendingEdit>(it.getString(0)) else null }

private fun SQLiteDatabase.lookup(id: UUID) = lookup("id = ?", arrayOf(id.toString()))

// A returning collection may already contain an addition whose reply was lost.
// Retry only immutable requests for the authenticated collection and generation.
internal fun SQLiteDatabase.unconfirmed(
    source: Source,
    id: UUID? = null,
    additionsOnly: Boolean = false
): PendingEdit? = rawQuery(
    "SELECT payload FROM collection_edit WHERE collection_id = ? AND deliver = 1 ORDER BY rowid",
    arrayOf(source.collectionId.toString())
).use { rows ->
    while (rows.moveToNext()) {
        val item = Json.decodeFromString<PendingEdit>(rows.getString(0))
        if (additionsOnly && item.edit.change !is Change.Add) continue
        if (item.sent && item.edit.source == source && (id == null || item.edit.operationId == id)) return item
    }
    null
}

private fun SQLiteDatabase.discard(item: PendingEdit) {
    delete("collection_edit", "id = ?", arrayOf(item.edit.operationId.toString()))
    if (!item.review) delete("collection_position", "slot = $OVERLAY AND $KEY", item.display().key.args())
}

// Assign a sequence number within the write transaction, independent of clock
// skew between devices. Retries and snapshot reconciliation keep that number.
private fun SQLiteDatabase.nextAddition(): Long =
    rawQuery("SELECT COALESCE(MAX(local_addition), 0) + 1 FROM collection_position WHERE slot = $OVERLAY", null)
        .use {
            check(it.moveToFirst())
            it.getLong(0)
        }

private fun SQLiteDatabase.overlayPosition(item: PendingEdit): Position {
    val row = item.display()
    if (item.original != null) {
        // A frozen edit can still refer to the previous snapshot. Its receipt must stay
        // unchanged, but never mix quotes or deck memberships from different snapshots.
        if (item.sent) {
            val current = baseline(row.key)
            return row.copy(details = current?.details, inDeck = current?.inDeck == true)
        }
        return row
    }
    if (row.set == null) return row
    // The active snapshot retains set metadata even when local removals hide every saved copy.
    val matching = row.collectorNumber?.let { savedNumber(row.set, it) }
    val saved = matching ?: rawQuery(
        "SELECT payload FROM collection_position WHERE slot = $ACTIVE_SLOT AND set_code = ? LIMIT 1",
        arrayOf(row.set)
    ).use { cursor ->
        if (!cursor.moveToFirst()) return row
        Json.decodeFromString<Position>(cursor.getString(0))
    }
    // The set can supply its totals and year, but only an exact number can supply
    // the universe, effective factions and eligibility shared across variants.
    val numberFields = matching?.gallery
    return row.copy(
        groupId = matching?.groupId ?: row.groupId,
        setName = saved.setName ?: row.setName,
        setSize = saved.setSize,
        setOwned = saved.setOwned,
        // Keep older snapshots without per-number eligibility on their saved set total.
        gallery = saved.gallery?.let { fields ->
            GalleryFields(
                types = emptyList(),
                colors = null,
                rarity = null,
                token = false,
                factions = numberFields?.factions.orEmpty(),
                artists = emptyList(),
                universe = numberFields?.universe ?: "unknown",
                setYear = fields.setYear,
                countsForProgress = numberFields?.countsForProgress == true
            )
        }
    )
}

// The numeric sort key can match both 7a and 007a, so verify the exact printed number as well.
private fun SQLiteDatabase.savedNumber(code: String, number: String): Position? = rawQuery(
    "SELECT payload FROM collection_position WHERE slot = $ACTIVE_SLOT AND set_code = ? AND sort_number = ?",
    arrayOf(code, number.collectorSortKey())
).use { cursor ->
    while (cursor.moveToNext()) {
        val saved = Json.decodeFromString<Position>(cursor.getString(0))
        if (saved.collectorNumber == number) return saved
    }
    null
}

private fun SQLiteDatabase.insertOverlay(item: PendingEdit) {
    if (item.review || item.desired == 0) return
    val row = overlayPosition(item).values(OVERLAY).apply { put("local_addition", item.localAddition) }
    insertOrThrow("collection_position", null, row)
}

private fun SQLiteDatabase.save(queued: PendingEdit) {
    val addition = if (!queued.review && queued.desired > (queued.original?.quantity ?: 0)) {
        queued.localAddition ?: nextAddition()
    } else {
        null
    }
    val item = queued.copy(localAddition = addition)
    val position = item.display()
    val values = ContentValues().apply {
        put("id", item.edit.operationId.toString())
        put("collection_id", item.edit.source.collectionId.toString())
        put("printing_id", position.key.printingId)
        put("language", position.key.language)
        put("finish", position.key.finish.name)
        put("masks", !item.review)
        put("deliver", item.outcome == null)
        put("payload", Json.encodeToString(item))
    }
    insertOrThrow("collection_edit", null, values)
    insertOverlay(item)
}

// Rebuild derived rows on upgrade without acknowledging in-flight requests
// or changing the order in which the queue delivers them.
internal fun SQLiteDatabase.rebuildEditOverlay() {
    delete("collection_position", "slot = $OVERLAY", null)
    for ((index, queued) in activeEdits().withIndex()) {
        if (queued.review) continue
        val current = queued.original?.key?.let { baseline(it) }
        val item = queued.withFreshMetadata(current)
        val indexed = if (item.localAddition == null && item.desired > (item.original?.quantity ?: 0)) {
            item.copy(localAddition = index + 1L)
        } else {
            item
        }
        if (indexed != queued || indexed.original == null) {
            update(
                "collection_edit",
                ContentValues().apply {
                    put("language", indexed.display().key.language)
                    put("payload", Json.encodeToString(indexed))
                },
                "id = ?",
                arrayOf(item.edit.operationId.toString())
            )
        }
        insertOverlay(indexed)
    }
}

// Catalog refreshes can change the name, facets or progress without
// changing the inventory revision. Keep the edit and its delivery state.
private fun PendingEdit.withFreshMetadata(current: Position?): PendingEdit =
    if (current != null && current.revision == original?.revision) copy(original = current) else this

// Called only inside the snapshot publication transaction, including no-change syncs.
internal fun SQLiteDatabase.reconcile(source: Source) {
    delete("collection_position", "slot = $OVERLAY", null)
    // A settled edit must not block a later addition that merged into the same desktop key.
    // A restore still requires review, even if the previous generation sent a receipt.
    val edits = activeEdits().filterNot {
        it.edit.source == source && it.outcome is Outcome.Applied && it.laterQuantity == null
    }
    delete("collection_edit", "collection_id = ?", arrayOf(source.collectionId.toString()))
    val occupied = edits.mapNotNull { it.original?.key }.toMutableSet()
    for (queued in edits) {
        val item = queued.copy(awaitingSnapshot = false)
        val result = item.outcome
        val current = item.original?.key?.let { baseline(it) }
        when {
            item.edit.source != source -> save(item.copy(outcome = Outcome.Restored(source), current = current))
            result is Outcome.Applied -> {
                val confirmed = baseline(result.key)
                val next = item.afterReceipt(result, confirmed) ?: continue
                if (item.original == null && !occupied.add(result.key)) {
                    save(next.copy(outcome = Outcome.Conflict(confirmed), current = confirmed))
                } else {
                    save(next)
                }
            }
            item.review -> save(item.copy(current = current))
            !item.sent && item.original != null && item.original.revision != current?.revision ->
                save(item.copy(outcome = Outcome.Conflict(current), current = current))
            else -> save(item.withFreshMetadata(current))
        }
    }
}

internal class CollectionEditQueue(private val database: CollectionSnapshotDatabase) {
    private suspend fun write(action: SQLiteDatabase.() -> Unit) = withContext(Dispatchers.IO) {
        database.writableDatabase.writeTransaction(action)
        database.changes.update { it + 1 }
    }

    suspend fun enqueue(edit: Edit) = write {
        require(source() == edit.source)
        when (val change = edit.change) {
            is Change.Add -> {
                require(change.card.valid())
                save(PendingEdit(edit, null))
            }
            is Change.SetQuantity -> {
                require(change.quantity in 1..MAX_QUANTITY)
                modify(edit, change.key, change.revision) { change.quantity }
            }
            is Change.Remove -> modify(edit, change.key, change.revision) { 0 }
        }
    }

    suspend fun adjust(source: Source, position: Position, delta: Int) = write {
        require(source() == source && (delta == -1 || delta == 1))
        val edit = Edit(source, UUID.randomUUID(), position.changeTo(position.quantity))
        modify(edit, position.key, position.revision) { (it + delta).coerceIn(1, MAX_QUANTITY) }
    }

    private fun SQLiteDatabase.modify(edit: Edit, key: PositionKey, revision: String, count: (Int) -> Int) {
        val previous = lookup(KEY, key.args())
        val item = previous ?: PendingEdit(edit, requireNotNull(baseline(key)))
        val visible = previous?.display() ?: requireNotNull(item.original)
        require(item.edit.source == edit.source && revision == visible.revision && visible.quantity > 0)
        val next = item.withQuantity(count(visible.quantity))
        if (previous != null) discard(previous)
        if (next != null) {
            save(if (next.desired > visible.quantity) next.copy(localAddition = null) else next)
        }
    }

    suspend fun cancel(id: UUID) = write {
        val item = requireNotNull(lookup(id))
        require(!item.sent && !item.review)
        discard(item)
    }

    suspend fun resolve(id: UUID, replacement: Edit?) = write {
        val item = requireNotNull(lookup(id))
        require(item.review && !item.awaitingSnapshot)
        discard(item)
        if (replacement != null) {
            require(replacement.source == source() && replacement.operationId != id)
            val current = item.current
            if (item.original == null) {
                val card = (item.edit.change as Change.Add).card.copy(quantity = item.desired)
                require(replacement.change == Change.Add(card) && card.valid())
            } else {
                require(current != null && current == baseline(current.key))
                require(lookup(KEY, current.key.args()) == null)
                require(item.desired in 0..MAX_QUANTITY && replacement.change == current.changeTo(item.desired))
            }
            save(PendingEdit(replacement, current))
        }
    }

    suspend fun freeze(source: Source): Edit? {
        var frozen: Edit? = null
        var changed = false
        withContext(Dispatchers.IO) {
            database.writableDatabase.writeTransaction {
                if (source() != source) {
                    frozen = unconfirmed(source)?.edit
                    return@writeTransaction
                }
                val item = lookup("deliver = 1") ?: return@writeTransaction
                require(item.edit.source == source)
                if (!item.sent) {
                    changed = true
                    update(
                        "collection_edit",
                        ContentValues().apply { put("payload", Json.encodeToString(item.copy(sent = true))) },
                        "id = ?",
                        arrayOf(item.edit.operationId.toString())
                    )
                }
                frozen = item.edit
            }
            if (changed) database.changes.update { it + 1 }
        }
        return frozen
    }

    suspend fun record(source: Source, reply: EditReply) = write {
        val active = source() == source
        val id = reply.operationId
        val item = requireNotNull(if (active) lookup(id) else unconfirmed(source, id))
        require(item.sent && item.outcome == null && item.edit.source == source)
        item.validateReply(reply.outcome)
        val settled = item.copy(
            outcome = reply.outcome,
            current = (reply.outcome as? Outcome.Conflict)?.current,
            awaitingSnapshot = true
        )
        if (active) {
            discard(item)
            save(settled)
        } else {
            // Leave the visible collection and its overlay intact until the download commits.
            val receipt = ContentValues().apply {
                put("deliver", false)
                put("masks", !settled.review)
                put("payload", Json.encodeToString(settled))
            }
            update("collection_edit", receipt, "id = ?", arrayOf(id.toString()))
        }
    }
}
