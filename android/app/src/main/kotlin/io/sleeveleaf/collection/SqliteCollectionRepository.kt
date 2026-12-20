package io.sleeveleaf.collection

import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteException
import android.database.sqlite.SQLiteOpenHelper
import android.icu.lang.UCharacter
import java.io.Closeable
import java.util.UUID
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.transform
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json

internal const val ACTIVE_SLOT = "(SELECT slot FROM confirmed_snapshot WHERE singleton = 1)"

/** API 26 provides SQLiteOpenHelper.close() but does not implement AutoCloseable for Kotlin use. */
internal class CollectionSnapshotDatabase(context: Context, name: String = "confirmed-collection.db") :
    SQLiteOpenHelper(context.applicationContext, name, null, 12),
    Closeable {
    val installs = Mutex()
    val changes = MutableStateFlow(0L)
    val syncTimes = MutableStateFlow(0L)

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
        db.addGalleryColumns()
        db.createLibrary()
        db.createEditQueue()
        db.execSQL("CREATE INDEX collection_variants ON collection_position(slot, group_id, language, finish)")
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
        check(oldVersion in 1..11 && newVersion == 12) {
            "Unsupported collection database upgrade: $oldVersion to $newVersion"
        }
        db.addGalleryColumns()
        db.createLibrary()
        db.rebuildGalleryIndex()
        if (oldVersion < 7) db.createEditQueue()
        db.rebuildEditOverlay()
    }
}

// Share one successful result across screens, without keeping a collector running.
// A writer can commit while a cursor is being read. Skip that result and let
// StateFlow deliver the latest revision instead of publishing a stale summary.
internal fun <T> StateFlow<Long>.cachedRead(query: () -> T): Flow<T> {
    val lock = Mutex()
    var last: Pair<Long, T>? = null
    return transform { revision ->
        val result = lock.withLock {
            if (value != revision) return@withLock null
            last?.takeIf { it.first == revision } ?: (revision to query()).also { last = it }
        }
        if (result != null && value == revision) emit(result.second)
    }.distinctUntilChanged().flowOn(Dispatchers.IO)
}

internal class SqliteCollectionRepository(private val database: CollectionSnapshotDatabase) : CollectionRepository {
    private val queue = CollectionEditQueue(database)
    override val pending = read { it.activeEdits() }

    override suspend fun clearLocalCopy(): Boolean = withContext(Dispatchers.IO) {
        database.installs.withLock {
            var cleared = false
            database.writableDatabase.writeTransaction {
                val pending = withRows(
                    "SELECT 1 FROM collection_edit " +
                        "WHERE collection_id = (SELECT collection_id FROM confirmed_snapshot)",
                    null
                ) { it.moveToFirst() }
                if (!pending) {
                    for (table in snapshotTables) delete(table, null, null)
                    delete("confirmed_snapshot", null, null)
                    cleared = true
                }
            }
            if (cleared) database.changes.update { it + 1 }
            cleared
        }
    }

    override suspend fun hasUnconfirmedAddition(source: Source): Boolean = withContext(Dispatchers.IO) {
        database.readableDatabase.unconfirmed(source, additionsOnly = true) != null
    }

    override suspend fun previewIds(): List<String> = withContext(Dispatchers.IO) {
        database.readableDatabase.withRows(
            "SELECT DISTINCT printing_id FROM collection_position WHERE slot = $ACTIVE_SLOT ORDER BY printing_id",
            null
        ) { cursor ->
            buildList { while (cursor.moveToNext()) add(cursor.getString(0)) }
        }
    }

    override suspend fun enqueue(edit: Edit) = queue.enqueue(edit)

    override suspend fun adjust(source: Source, position: Position, delta: Int) = queue.adjust(source, position, delta)

    override suspend fun cancelUnsent(operationId: UUID) = queue.cancel(operationId)

    override suspend fun resolve(operationId: UUID, replacement: Edit?) = queue.resolve(operationId, replacement)

    override suspend fun nextForDelivery(source: Source): Edit? = queue.freeze(source)

    override suspend fun recordReply(source: Source, reply: EditReply) = queue.record(source, reply)

    private val statusChanges = database.changes.combine(database.syncTimes) { _, _ -> Unit }
    override val confirmed: Flow<ConfirmedSnapshot?> = read(statusChanges) { db ->
        db.withRows(
            "SELECT collection_id, generation, snapshot_id, synced_at FROM confirmed_snapshot",
            null
        ) { cursor ->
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

    override val decks = read { db ->
        db.withRows(
            "SELECT id, name FROM collection_deck WHERE slot = $ACTIVE_SLOT ORDER BY name COLLATE NOCASE",
            null
        ) { cursor ->
            buildMap { while (cursor.moveToNext()) put(cursor.getString(0), cursor.getString(1)) }
        }
    }

    override fun activity(limit: Int) = read { db ->
        db.withRows(
            "SELECT payload FROM collection_activity WHERE slot = $ACTIVE_SLOT ORDER BY id DESC LIMIT ?",
            arrayOf(limit.toString())
        ) { cursor ->
            buildList { while (cursor.moveToNext()) add(Json.decodeFromString<ActivityRecord>(cursor.getString(0))) }
        }
    }

    override val navigation = database.changes.cachedRead {
        val db = database.readableDatabase
        val sql = "SELECT navigation FROM visible_position ORDER BY display_key, language, finish"
        db.withRows(sql, null) { cursor ->
            buildMap<Variant, NavCard> {
                while (cursor.moveToNext()) {
                    val card = Json.decodeFromString<NavCard>(cursor.getString(0))
                    val first = putIfAbsent(card.variant, card)
                    if (first != null) {
                        put(card.variant, first.copy(names = (first.names + card.names).distinct()))
                    }
                }
            }.values.toList()
        }
    }

    override fun related(groups: List<String>) = read { db ->
        groups.distinct().chunked(400).flatMap { ids ->
            val marks = ids.joinToString { "?" }
            db.positions(
                "SELECT payload FROM visible_position WHERE group_id IN ($marks) ORDER BY display_key",
                ids.toTypedArray()
            )
        }.groupBy(Position::variant).map { (variant, positions) -> GalleryRow(variant, positions) }
    }

    override fun deckOptions(deck: String) = read { it.summarize(null, deck) }

    override val galleryOptions = database.changes.cachedRead { database.readableDatabase.summarize(null) }

    override fun albumOptions(code: String) = read { it.summarize(code) }

    override fun pagedGallery(query: GalleryQuery, limits: Flow<Int>) =
        galleryWindow(database.changes, limits) { offset, limit -> gallery(query, offset, limit).first() }

    override fun gallery(query: GalleryQuery, offset: Int, limit: Int): Flow<List<GalleryRow>> {
        require(offset >= 0 && limit > 0)
        val filters = mutableListOf<String>()
        val args = mutableListOf<String>()
        query.deck?.let {
            args.add(deckKey(it))
        }
        (query.album ?: query.set)?.let {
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
        // A facet match selects the tile. Its quantity, dates and edit targets
        // still cover all positions of that exact language and finish.
        val groupFilters = mutableListOf<String>()
        if (query.filters.isNotEmpty() || query.properties.active) {
            val facets = query.filters.entries.map { (facet, value) ->
                args.add(facetKey(facet, value))
                "instr(facets, ?) > 0"
            }
            val conditions = facets.toMutableList()
            if (query.properties.active) conditions.add(query.properties.predicate(query.selected(Facet.TYPE), args))
            groupFilters.add("MAX(${conditions.joinToString(" AND ")}) = 1")
        }
        val search = foldSearchText(query.search.trim())
        if (search.isNotEmpty()) {
            args.add(search)
            groupFilters.add("MAX(instr(search_text, ?)) > 0")
        }
        args.add(limit.toString())
        args.add(offset.toString())
        // Apply the same deterministic order to both the page and its expanded positions.
        val sort = when (query.order) {
            CardOrder.NAME, CardOrder.YEAR_ASC, CardOrder.YEAR_DESC, CardOrder.MOST, CardOrder.FEWEST,
            CardOrder.PRICE_ASC, CardOrder.PRICE_DESC ->
                if (query.album == null) query.order.sql + ", " + CardOrder.RECENT.sql else query.order.sql
            else -> query.order.sql
        }
        val order = sort + ", album, number IS NULL, number, group_id, " +
            "CASE finish WHEN 'NONFOIL' THEN 0 WHEN 'FOIL' THEN 1 ELSE 2 END, language"
        // Name, year and unit price need the representative before applying the page limit.
        val page = when (query.order) {
            CardOrder.NAME, CardOrder.YEAR_ASC, CardOrder.YEAR_DESC, CardOrder.PRICE_ASC, CardOrder.PRICE_DESC ->
                """
                SELECT grouped.*, representative.sort_name AS name, representative.release_year AS year,
                    representative.unit_cents AS price
                FROM grouped JOIN scoped AS representative USING (group_id, language, finish, display_key)
                """
            else -> "SELECT * FROM grouped"
        }
        val sql = """
            WITH scoped AS (
                SELECT * FROM visible_position ${if (query.deck != null) "WHERE instr(deck_ids, ?) > 0" else ""}
            ), grouped AS (
                SELECT group_id, language, finish, MIN(display_key) AS display_key,
                    MIN(set_code) AS album, MIN(sort_number) AS number, MAX(added_at) AS added,
                    MAX(local_addition) AS local_order, SUM(quantity) AS copies
                FROM scoped AS p
                ${if (filters.isEmpty()) "" else "WHERE " + filters.joinToString(" AND ")}
                GROUP BY group_id, language, finish
                ${if (groupFilters.isEmpty()) "" else "HAVING " + groupFilters.joinToString(" AND ")}
            ), page AS (
                $page
                ORDER BY $order
                LIMIT ? OFFSET ?
            )
            SELECT position.payload
            FROM page JOIN scoped AS position USING (group_id, language, finish)
            ORDER BY $order, position.display_key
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
            ORDER BY display_key
            """.trimIndent(),
            arrayOf(variant.groupId, variant.language, variant.finish.name)
        )
        positions.takeIf { it.isNotEmpty() }?.let { GalleryRow(variant, it) }
    }

    override fun ownedAt(set: String, number: String): Flow<List<Position>?> = read { db ->
        // The sort key narrows the indexed lookup, but 7a and 007a are different printings.
        db.withRows(
            """
            SELECT p.payload FROM confirmed_snapshot s LEFT JOIN visible_position p
            ON p.set_code = ? AND p.sort_number = ?
            ORDER BY p.language, p.finish, p.display_key
            """.trimIndent(),
            arrayOf(set.lowercase(), number.collectorSortKey())
        ) { cursor ->
            if (!cursor.moveToFirst()) return@withRows null
            buildList {
                do {
                    if (cursor.isNull(0)) continue
                    val position = Json.decodeFromString<Position>(cursor.getString(0))
                    if (position.collectorNumber == number) add(position)
                } while (cursor.moveToNext())
            }
        }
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
                val inactiveSlot = db.withRows("SELECT 1 - slot FROM confirmed_snapshot", null) {
                    if (it.moveToFirst()) it.getInt(0) else 0
                }
                // Discard any rows staged by an interrupted transfer.
                db.clearSlot(inactiveSlot)
                val summary = SummaryBuilder()
                incoming.stage(chunks, history = { records ->
                    db.writeTransaction {
                        for (record in records) {
                            execSQL(
                                "INSERT INTO collection_activity VALUES (?, ?, ?)",
                                arrayOf<Any>(inactiveSlot, record.id, Json.encodeToString(record))
                            )
                        }
                    }
                }) { rows ->
                    currentCoroutineContext().ensureActive()
                    db.writeTransaction {
                        for (row in rows) {
                            val entry = row.summaryRow()
                            summary.add(entry)
                            insertOrThrow("collection_position", null, row.values(inactiveSlot, entry))
                            indexFaces(inactiveSlot, row)
                        }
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
                    for ((id, name) in incoming.library?.decks.orEmpty()) {
                        execSQL("INSERT INTO collection_deck VALUES (?, ?, ?)", arrayOf<Any>(inactiveSlot, id, name))
                    }
                    saveSummary(inactiveSlot, summary)
                    reconcile(incoming.source)
                    clearSlot(1 - inactiveSlot)
                }
                database.changes.update { it + 1 }
            }
        }
    }

    override suspend fun markSynced(source: Source, snapshotId: String): Boolean = withContext(Dispatchers.IO) {
        database.installs.withLock {
            val timestamp = ContentValues().apply { put("synced_at", System.currentTimeMillis()) }
            var updated = false
            var settling = false
            database.writableDatabase.writeTransaction {
                updated = update(
                    "confirmed_snapshot",
                    timestamp,
                    "singleton = 1 AND collection_id = ? AND generation = ? AND snapshot_id = ?",
                    arrayOf(source.collectionId.toString(), source.generation.toString(), snapshotId)
                ) == 1
                // An unchanged manifest can still settle receipts from an interrupted sync.
                if (updated && activeEdits().any { it.awaitingSnapshot }) {
                    reconcile(source)
                    settling = true
                }
            }
            if (settling) {
                database.changes.update { it + 1 }
            } else if (updated) {
                database.syncTimes.update { it + 1 }
            }
            updated
        }
    }

    private fun <T> read(changes: Flow<*> = database.changes, query: (SQLiteDatabase) -> T): Flow<T> = changes.map {
        withContext(Dispatchers.IO) { query(database.readableDatabase) }
    }.distinctUntilChanged()
}

internal inline fun <T> SQLiteDatabase.withRows(sql: String, args: Array<String>?, read: (Cursor) -> T): T {
    val cursor = rawQuery(sql, args)
    try {
        return read(cursor)
    } finally {
        cursor.close()
    }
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

private fun SQLiteDatabase.positions(sql: String, args: Array<String>): List<Position> = withRows(sql, args) { cursor ->
    buildList {
        while (cursor.moveToNext()) add(Json.decodeFromString<Position>(cursor.getString(0)))
    }
}

internal fun Position.variant() = Variant(groupId, key.language, key.finish)

private fun SQLiteDatabase.summarize(code: String?, deck: String? = null): GalleryOptions {
    if (code == null && deck == null) {
        // A pending removal can mask a position without adding an overlay row.
        withRows(
            """
            SELECT payload FROM gallery_summary WHERE slot = $ACTIVE_SLOT AND NOT EXISTS (
                SELECT 1 FROM collection_edit
                WHERE collection_id = (SELECT collection_id FROM confirmed_snapshot) AND masks = 1
            )
            """.trimIndent(),
            null
        ) { rows ->
            if (rows.moveToFirst()) return Json.decodeFromString<GalleryOptions>(rows.getString(0))
        }
    }
    val where = when {
        deck != null -> " WHERE instr(deck_ids, ?) > 0"
        code != null -> " WHERE set_code = ?"
        else -> ""
    }
    val parameter = deck?.let(::deckKey) ?: code
    return withRows("SELECT summary FROM visible_position$where", parameter?.let { arrayOf(it) }) { cursor ->
        val builder = SummaryBuilder()
        while (cursor.moveToNext()) builder.add(Json.decodeFromString<SummaryRow>(cursor.getString(0)))
        builder.build()
    }
}

private fun SQLiteDatabase.saveSummary(slot: Int, builder: SummaryBuilder) {
    val bytes = Json.encodeToString(builder.build()).encodeToByteArray()
    // Keep individual cursor rows small even if every card has different filter labels.
    if (bytes.size <= MAX_CHUNK_BYTES) {
        execSQL("INSERT OR REPLACE INTO gallery_summary VALUES (?, ?)", arrayOf<Any>(slot, bytes.decodeToString()))
    }
}

private fun SQLiteDatabase.addGalleryColumns() {
    val columns = withRows("PRAGMA table_info(collection_position)", null) { cursor ->
        buildSet { while (cursor.moveToNext()) add(cursor.getString(1)) }
    }
    for (column in listOf(
        "display_key TEXT",
        "sort_number TEXT",
        "release_year INTEGER",
        "added_at INTEGER",
        "local_addition INTEGER",
        "quantity INTEGER",
        "facets TEXT",
        "unit_cents INTEGER",
        "deck_ids TEXT",
        "navigation TEXT",
        "summary TEXT"
    )) {
        if (column.substringBefore(' ') !in columns) execSQL("ALTER TABLE collection_position ADD COLUMN $column")
    }
}

private fun SQLiteDatabase.rebuildGalleryIndex() {
    val summary = SummaryBuilder()
    var slot: Int? = null
    delete("gallery_summary", null, null)
    var after: Array<String>? = null
    while (true) {
        val boundary = if (after == null) "" else "AND (slot, printing_id, language, finish) > (?, ?, ?, ?)"
        // The edit queue rebuilds the overlay separately. Only reindex the confirmed snapshot here.
        // Close each read cursor before updating its page inside the upgrade transaction.
        val page = withRows(
            """
            SELECT slot, printing_id, language, finish, payload FROM collection_position
            WHERE slot = $ACTIVE_SLOT $boundary
            ORDER BY slot, printing_id, language, finish
            LIMIT 64
            """.trimIndent(),
            after
        ) { cursor ->
            buildList {
                while (cursor.moveToNext()) {
                    val position = Json.decodeFromString<Position>(cursor.getString(4))
                    val rowKey = Array(4) { cursor.getString(it) }
                    slot = cursor.getInt(0)
                    val entry = position.summaryRow()
                    summary.add(entry)
                    add(rowKey to position.indexValues(entry))
                }
            }
        }
        if (page.isEmpty()) break
        for ((key, values) in page) {
            update(
                "collection_position",
                values,
                "slot = ? AND printing_id = ? AND language = ? AND finish = ?",
                key
            )
        }
        after = page.last().first
    }
    slot?.let { saveSummary(it, summary) }
}

private fun foldSearchText(value: String): String = UCharacter.foldCase(value, UCharacter.FOLD_CASE_DEFAULT)

private fun Position.searchText(): String {
    val fields = listOfNotNull(name, printedName, collectorNumber, location) + searchNames
    return foldSearchText(fields.joinToString("\u001f"))
}

internal fun String.collectorSortKey(): String {
    val digits = takeWhile { it in '0'..'9' }
    val prefix = digits.toUIntOrNull()?.toString()?.padStart(10, '0')
    return (if (prefix == null) "0" else "1$prefix") + drop(digits.length)
}

private fun Position.indexValues(summary: SummaryRow) = ContentValues().apply {
    put("summary", Json.encodeToString(summary))
    // MIN selects the same first position as the detail view, even on SQLite before window functions.
    val priority = when {
        referenceArt -> 2
        key.printingId.startsWith("pending:") -> 1
        else -> 0
    }
    put("display_key", "$priority${key.printingId}")
    put("navigation", Json.encodeToString(NavCard(this@indexValues)))
    put("sort_name", (printedName ?: name).lowercase())
    put("search_text", searchText())
    put("sort_number", collectorNumber?.collectorSortKey())
    put("release_year", releaseYear)
    put("added_at", lastAddedAt)
    put("quantity", quantity)
    put("unit_cents", details?.quote?.cents)
    put("deck_ids", details?.decks?.joinToString("", transform = ::deckKey))
    put(
        "facets",
        buildString {
            for ((facet, labels) in summary.facets) {
                for (label in labels) append(facetKey(facet, label))
            }
        }
    )
}

internal fun Position.values(slot: Int, summary: SummaryRow = summaryRow()) = indexValues(summary).apply {
    put("slot", slot)
    put("printing_id", key.printingId)
    put("language", key.language)
    put("finish", key.finish.name)
    put("group_id", groupId)
    put("set_code", set?.lowercase())
    put("payload", Json.encodeToString(this@values))
}

private fun deckKey(id: String) = "|$id|"

private val snapshotTables = listOf(
    "collection_position",
    "collection_deck",
    "collection_activity",
    "card_face",
    "gallery_summary"
)

private fun SQLiteDatabase.clearSlot(slot: Int) {
    for (table in snapshotTables) delete(table, "slot = ?", arrayOf(slot.toString()))
}

private fun SQLiteDatabase.createLibrary() {
    execSQL("CREATE TABLE IF NOT EXISTS gallery_summary(slot INTEGER PRIMARY KEY, payload TEXT NOT NULL)")
    execSQL("CREATE TABLE IF NOT EXISTS collection_deck(slot INTEGER, id TEXT, name TEXT, PRIMARY KEY(slot, id))")
    execSQL(
        "CREATE TABLE IF NOT EXISTS collection_activity(slot INTEGER, id INTEGER, payload TEXT, PRIMARY KEY(slot, id))"
    )
    execSQL(
        """CREATE TABLE IF NOT EXISTS card_face(
            slot INTEGER, printing_id TEXT, ordinal INTEGER, rules TEXT, keywords TEXT,
            mana REAL, types TEXT, subtypes TEXT, power REAL, toughness REAL,
            power_variable INTEGER, toughness_variable INTEGER,
            PRIMARY KEY(slot, printing_id, ordinal)) WITHOUT ROWID"""
    )
}
