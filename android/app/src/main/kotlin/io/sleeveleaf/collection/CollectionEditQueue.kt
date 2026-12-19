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

private fun SQLiteDatabase.source(): Source =
    rawQuery("SELECT collection_id, generation FROM confirmed_snapshot", null).use {
        check(it.moveToFirst())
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

private fun SQLiteDatabase.discard(item: PendingEdit) {
    delete("collection_edit", "id = ?", arrayOf(item.edit.operationId.toString()))
    if (!item.review) delete("collection_position", "slot = $OVERLAY AND $KEY", item.display().key.args())
}

private fun SQLiteDatabase.save(item: PendingEdit) {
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
    if (!item.review && position.quantity > 0) insertOrThrow("collection_position", null, position.values(OVERLAY))
}

// Called only inside the snapshot publication transaction, including no-change syncs.
internal fun SQLiteDatabase.reconcile(source: Source) {
    delete("collection_position", "slot = $OVERLAY", null)
    val edits = activeEdits()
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
            else -> save(item)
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
        if (next != null) save(next)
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
        write {
            if (source() != source) return@write
            val item = lookup("deliver = 1") ?: return@write
            require(item.edit.source == source)
            if (!item.sent) {
                update(
                    "collection_edit",
                    ContentValues().apply { put("payload", Json.encodeToString(item.copy(sent = true))) },
                    "id = ?",
                    arrayOf(item.edit.operationId.toString())
                )
            }
            frozen = item.edit
        }
        return frozen
    }

    suspend fun record(source: Source, reply: EditReply) = write {
        val item = requireNotNull(lookup(reply.operationId))
        require(item.sent && item.outcome == null && item.edit.source == source && source == source())
        item.validateReply(reply.outcome)
        discard(item)
        save(
            item.copy(
                outcome = reply.outcome,
                current = (reply.outcome as? Outcome.Conflict)?.current,
                awaitingSnapshot = true
            )
        )
    }
}
