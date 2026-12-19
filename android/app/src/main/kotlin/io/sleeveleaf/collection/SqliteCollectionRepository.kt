package io.sleeveleaf.collection

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteException
import android.database.sqlite.SQLiteOpenHelper
import android.icu.lang.UCharacter
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json

internal const val ACTIVE_SLOT = "(SELECT slot FROM confirmed_snapshot WHERE singleton = 1)"

/** Reuse one database helper for the app's confirmed collection. */
internal class CollectionSnapshotDatabase(context: Context, name: String = "confirmed-collection.db") :
    SQLiteOpenHelper(context.applicationContext, name, null, 3) {
    val installs = Mutex()
    val changes = MutableStateFlow(0L)

    companion object {
        private var shared: CollectionSnapshotDatabase? = null

        @Synchronized
        fun forApp(context: Context): CollectionSnapshotDatabase =
            shared ?: CollectionSnapshotDatabase(context).also { shared = it }
    }

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL(
            """
            CREATE TABLE confirmed_snapshot (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                slot INTEGER NOT NULL CHECK (slot IN (0, 1)),
                collection_id TEXT NOT NULL,
                generation TEXT NOT NULL,
                snapshot_id TEXT NOT NULL,
                synced_at INTEGER NOT NULL
            )
            """.trimIndent()
        )
        db.execSQL(
            """
            CREATE TABLE collection_position (
                slot INTEGER NOT NULL,
                printing_id TEXT NOT NULL,
                language TEXT NOT NULL,
                finish TEXT NOT NULL,
                group_id TEXT NOT NULL,
                set_code TEXT,
                sort_name TEXT NOT NULL,
                search_text TEXT NOT NULL,
                payload TEXT NOT NULL,
                PRIMARY KEY (slot, printing_id, language, finish)
            ) WITHOUT ROWID
            """.trimIndent()
        )
        db.createEditQueue()
        db.execSQL("CREATE INDEX collection_variants ON collection_position(slot, group_id, language, finish)")
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
        check(oldVersion in 1..2 && newVersion == 3) {
            "Unsupported collection database upgrade: $oldVersion to $newVersion"
        }
        if (oldVersion == 1) db.rebuildSearchText()
        db.createEditQueue()
    }
}

internal class SqliteCollectionRepository(private val database: CollectionSnapshotDatabase) : CollectionRepository {
    private val queue = CollectionEditQueue(database)
    override val pending = read { it.activeEdits() }

    override suspend fun clearLocalCopy(): Boolean = withContext(Dispatchers.IO) {
        database.installs.withLock {
            var cleared = false
            database.writableDatabase.writeTransaction {
                val pending = rawQuery(
                    "SELECT 1 FROM collection_edit " +
                        "WHERE collection_id = (SELECT collection_id FROM confirmed_snapshot)",
                    null
                ).use { it.moveToFirst() }
                if (!pending) {
                    delete("collection_position", null, null)
                    delete("confirmed_snapshot", null, null)
                    cleared = true
                }
            }
            if (cleared) database.changes.update { it + 1 }
            cleared
        }
    }

    override suspend fun previewIds(): List<String> = withContext(Dispatchers.IO) {
        database.readableDatabase.rawQuery(
            "SELECT DISTINCT printing_id FROM collection_position WHERE slot = $ACTIVE_SLOT ORDER BY printing_id",
            null
        ).use { cursor ->
            buildList { while (cursor.moveToNext()) add(cursor.getString(0)) }
        }
    }

    override suspend fun enqueue(edit: Edit) = queue.enqueue(edit)

    override suspend fun adjust(source: Source, position: Position, delta: Int) = queue.adjust(source, position, delta)

    override suspend fun cancelUnsent(operationId: UUID) = queue.cancel(operationId)

    override suspend fun resolve(operationId: UUID, replacement: Edit?) = queue.resolve(operationId, replacement)

    override suspend fun nextForDelivery(source: Source): Edit? = queue.freeze(source)

    override suspend fun recordReply(source: Source, reply: EditReply) = queue.record(source, reply)

    override val confirmed: Flow<ConfirmedSnapshot?> = read { db ->
        db.rawQuery(
            "SELECT collection_id, generation, snapshot_id, synced_at FROM confirmed_snapshot",
            null
        ).use { cursor ->
            if (cursor.moveToFirst()) {
                ConfirmedSnapshot(
                    Source(UUID.fromString(cursor.getString(0)), UUID.fromString(cursor.getString(1))),
                    cursor.getString(2),
                    cursor.getLong(3)
                )
            } else {
                null
            }
        }
    }

    override val galleryOptions: Flow<GalleryOptions> = read { db ->
        db.rawQuery(
            "SELECT DISTINCT set_code, language FROM visible_position",
            null
        ).use { cursor ->
            val sets = sortedSetOf<String>()
            val languages = sortedSetOf<String>()
            while (cursor.moveToNext()) {
                cursor.getString(0)?.let(sets::add)
                languages.add(cursor.getString(1))
            }
            GalleryOptions(sets.toList(), languages.toList())
        }
    }

    override fun gallery(query: GalleryQuery, offset: Int, limit: Int): Flow<List<GalleryRow>> {
        require(offset >= 0 && limit > 0)
        val filters = mutableListOf<String>()
        val args = mutableListOf<String>()
        query.set?.let {
            filters.add("set_code = ?")
            args.add(it.lowercase())
        }
        query.language?.let {
            filters.add("language = ?")
            args.add(it)
        }
        if (query.foilsOnly) {
            filters.add("finish IN ('FOIL', 'ETCHED')")
        }
        val search = foldSearchText(query.search.trim())
        val matchingGroups = if (search.isEmpty()) {
            ""
        } else {
            args.add(search)
            "HAVING MAX(instr(search_text, ?)) > 0"
        }
        args.add(limit.toString())
        args.add(offset.toString())
        val sql = """
            WITH page AS (
                SELECT group_id, language, finish, MIN(sort_name) AS name
                FROM visible_position
                ${if (filters.isEmpty()) "" else "WHERE " + filters.joinToString(" AND ")}
                GROUP BY group_id, language, finish
                $matchingGroups
                ORDER BY name, group_id, language, finish
                LIMIT ? OFFSET ?
            )
            SELECT position.payload
            FROM page JOIN visible_position AS position
                ON position.group_id = page.group_id
                AND position.language = page.language
                AND position.finish = page.finish
            ORDER BY page.name, page.group_id, page.language, page.finish, position.printing_id
        """.trimIndent()
        return read { db ->
            db.positions(sql, args.toTypedArray()).groupBy(Position::variant).map { (variant, positions) ->
                GalleryRow(variant, positions)
            }
        }
    }

    override fun details(variant: Variant): Flow<GalleryRow?> = read { db ->
        val positions = db.positions(
            """
            SELECT payload FROM visible_position
            WHERE group_id = ? AND language = ? AND finish = ?
            ORDER BY printing_id
            """.trimIndent(),
            arrayOf(variant.groupId, variant.language, variant.finish.name)
        )
        positions.takeIf { it.isNotEmpty() }?.let { GalleryRow(variant, it) }
    }

    override fun position(key: PositionKey): Flow<Position?> = read { db ->
        db.positions(
            """
            SELECT payload FROM visible_position
            WHERE printing_id = ? AND language = ? AND finish = ?
            """.trimIndent(),
            arrayOf(key.printingId, key.language, key.finish.name)
        ).singleOrNull()
    }

    override suspend fun install(expectedSource: Source, manifest: ByteArray, chunks: Flow<ByteArray>) {
        withContext(Dispatchers.IO) {
            val incoming = decodeCollectionManifest(manifest, expectedSource)
            database.installs.withLock {
                val db = database.writableDatabase
                val inactiveSlot = db.rawQuery("SELECT 1 - slot FROM confirmed_snapshot", null).use {
                    if (it.moveToFirst()) it.getInt(0) else 0
                }
                // Discard any rows staged by an interrupted transfer.
                db.delete("collection_position", "slot = ?", arrayOf(inactiveSlot.toString()))
                incoming.stage(chunks) { rows ->
                    currentCoroutineContext().ensureActive()
                    db.writeTransaction {
                        for (row in rows) insertOrThrow("collection_position", null, row.values(inactiveSlot))
                    }
                }
                currentCoroutineContext().ensureActive()
                db.writeTransaction {
                    val metadata = ContentValues().apply {
                        put("singleton", 1)
                        put("slot", inactiveSlot)
                        put("collection_id", incoming.source.collectionId.toString())
                        put("generation", incoming.source.generation.toString())
                        put("snapshot_id", incoming.snapshotId)
                        put("synced_at", System.currentTimeMillis())
                    }
                    insertWithOnConflict("confirmed_snapshot", null, metadata, SQLiteDatabase.CONFLICT_REPLACE)
                        .also { check(it == 1L) }
                    reconcile(incoming.source)
                    delete("collection_position", "slot = ?", arrayOf((1 - inactiveSlot).toString()))
                }
                database.changes.update { it + 1 }
            }
        }
    }

    override suspend fun markSynced(source: Source, snapshotId: String): Boolean = withContext(Dispatchers.IO) {
        database.installs.withLock {
            val timestamp = ContentValues().apply { put("synced_at", System.currentTimeMillis()) }
            var updated = false
            database.writableDatabase.writeTransaction {
                updated = update(
                    "confirmed_snapshot",
                    timestamp,
                    "singleton = 1 AND collection_id = ? AND generation = ? AND snapshot_id = ?",
                    arrayOf(source.collectionId.toString(), source.generation.toString(), snapshotId)
                ) == 1
                if (updated) reconcile(source)
            }
            if (updated) database.changes.update { it + 1 }
            updated
        }
    }

    private fun <T> read(query: (SQLiteDatabase) -> T): Flow<T> = database.changes.map {
        withContext(Dispatchers.IO) { query(database.readableDatabase) }
    }.distinctUntilChanged()
}

internal inline fun SQLiteDatabase.writeTransaction(write: SQLiteDatabase.() -> Unit) {
    beginTransactionNonExclusive()
    var failure: Throwable? = null
    try {
        write()
        setTransactionSuccessful()
    } catch (error: Throwable) {
        failure = error
        throw error
    } finally {
        try {
            endTransaction()
        } catch (error: SQLiteException) {
            // SQLite may have rolled back automatically on SQLITE_FULL.
            val original = failure ?: throw error
            original.addSuppressed(error)
        }
    }
}

private fun SQLiteDatabase.positions(sql: String, args: Array<String>): List<Position> =
    rawQuery(sql, args).use { cursor ->
        buildList {
            while (cursor.moveToNext()) add(Json.decodeFromString<Position>(cursor.getString(0)))
        }
    }

private fun Position.variant() = Variant(groupId, key.language, key.finish)

private fun SQLiteDatabase.rebuildSearchText() {
    var after: Array<String>? = null
    while (true) {
        val boundary = if (after == null) "" else "WHERE (slot, printing_id, language, finish) > (?, ?, ?, ?)"
        // Close each read cursor before updating its page inside the upgrade transaction.
        val page = rawQuery(
            """
            SELECT slot, payload FROM collection_position
            $boundary
            ORDER BY slot, printing_id, language, finish
            LIMIT 64
            """.trimIndent(),
            after
        ).use { cursor ->
            buildList {
                while (cursor.moveToNext()) {
                    val position = Json.decodeFromString<Position>(cursor.getString(1))
                    val key = position.key
                    val rowKey = arrayOf(cursor.getString(0), key.printingId, key.language, key.finish.name)
                    add(rowKey to position.searchText())
                }
            }
        }
        if (page.isEmpty()) return
        for ((key, text) in page) {
            update(
                "collection_position",
                ContentValues().apply { put("search_text", text) },
                "slot = ? AND printing_id = ? AND language = ? AND finish = ?",
                key
            )
        }
        after = page.last().first
    }
}

private fun foldSearchText(value: String): String = UCharacter.foldCase(value, UCharacter.FOLD_CASE_DEFAULT)

private fun Position.searchText(): String {
    val fields = listOfNotNull(name, printedName, collectorNumber, location) + searchNames
    return foldSearchText(fields.joinToString("\u001f"))
}

internal fun Position.values(slot: Int) = ContentValues().apply {
    put("slot", slot)
    put("printing_id", key.printingId)
    put("language", key.language)
    put("finish", key.finish.name)
    put("group_id", groupId)
    put("set_code", set?.lowercase())
    put("sort_name", name.lowercase())
    put("search_text", searchText())
    put("payload", Json.encodeToString(this@values))
}
