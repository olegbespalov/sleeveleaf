package io.sleeveleaf.scanner

import android.util.AtomicFile
import java.io.File
import java.security.MessageDigest
import java.text.Normalizer
import java.util.Locale
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject

internal data class Card(
    val id: String,
    val number: String,
    val name: String,
    val printedName: String?,
    val language: String,
    val finishes: List<String>
) {
    val displayName get() = printedName ?: name
    fun json() = JSONObject().put("id", id).put("number", number).put("name", name)
        .put("printed_name", printedName ?: JSONObject.NULL).put("lang", language)
        .put("finishes", JSONArray(finishes))

    companion object {
        fun read(obj: JSONObject): Card {
            val finishes = obj.getJSONArray("finishes")
            return Card(
                obj.getString("id"),
                obj.getString("number"),
                obj.getString("name"),
                obj.optString("printed_name").takeIf { !obj.isNull("printed_name") && it.isNotBlank() },
                obj.getString("lang"),
                (0 until finishes.length()).map { finishes.getString(it) }
            )
        }
    }
}

internal data class SetIndex(val code: String, val name: String, val cards: List<Card>) {
    // Build once on the same worker that loads the set. Preserve catalog order
    // when several printings match a normalized number or title.
    val byId = cards.associateBy(Card::id)
    private val byNumber = cards.groupBy { Matcher.number(it.number) }
    private val names = cards.map { Matcher.norm(it.name) to Matcher.norm(it.displayName) }
    private val byName = buildMap<String, MutableList<Card>> {
        cards.forEachIndexed { index, card ->
            val (english, printed) = names[index]
            getOrPut(english) { mutableListOf() }.add(card)
            if (printed != english) getOrPut(printed) { mutableListOf() }.add(card)
        }
    }

    fun numbered(number: String) = byNumber[Matcher.number(number)].orEmpty()

    fun matching(query: String): List<Card> {
        val numbered = numbered(query)
        if (numbered.isNotEmpty()) return numbered
        byName[query]?.let { return it }
        return cards.filterIndexed { i, _ -> query in names[i].first || query in names[i].second }
    }

    fun json() = JSONObject().put("code", code).put("name", name)
        .put("printings", JSONArray(cards.map(Card::json)))

    companion object {
        fun read(obj: JSONObject): SetIndex {
            val array = obj.getJSONArray("printings")
            require(array.length() in 1..16000)
            return SetIndex(
                obj.getString("code"),
                obj.getString("name"),
                (0 until array.length()).map { Card.read(array.getJSONObject(it)) }
            )
        }
    }
}

internal data class DraftLine(val printing: String, val language: String, val finish: String, val quantity: Int) {
    fun json() = JSONObject().put("printing_id", printing).put("language", language)
        .put("finish", finish).put("quantity", quantity)

    companion object {
        fun read(obj: JSONObject) = DraftLine(
            obj.getString("printing_id"),
            obj.getString("language"),
            obj.getString("finish"),
            obj.getInt("quantity")
        )
    }
}

internal data class SavedDraft(
    val index: SetIndex? = null,
    val lines: List<DraftLine> = emptyList(),
    val id: String = UUID.randomUUID().toString(),
    val pending: Boolean = false,
    val preferredLanguage: String = "en",
    val retired: Map<String, Card> = emptyMap(),
    val collectionId: UUID? = null
) {
    fun unavailable(line: DraftLine) = line.finish !in index?.byId?.get(line.printing)?.finishes.orEmpty()

    val canSend get() = lines.isNotEmpty() && (pending || lines.none(::unavailable))

    // Retain labels for repair only. Never use an obsolete printing for matching or change a pending receipt.
    fun refreshed(next: SetIndex): SavedDraft {
        require(lines.isEmpty() || index?.code == next.code)
        val missing = lines.mapNotNull { line ->
            if (next.byId.containsKey(line.printing)) return@mapNotNull null
            index?.byId?.get(line.printing) ?: retired[line.printing]
        }
        return copy(index = next, retired = missing.associateBy(Card::id))
    }

    fun payload() = JSONObject().put("id", id).put("set", checkNotNull(index).code)
        .put("entries", JSONArray(lines.map(DraftLine::json)))
}

internal class DraftFile(path: File) {
    private val file = AtomicFile(path)
    private val catalogs = File(path.parentFile, "${path.name}.sets")
    private var loaded: SetIndex? = null
    private var digest: String? = null

    private fun hash(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).toHexString()

    private fun loadIndex(obj: JSONObject): SetIndex? {
        // Older drafts embed the index. Move it out on the next successful save.
        if (!obj.has("catalog")) return obj.optJSONObject("index")?.let(SetIndex::read)
        val key = obj.getString("catalog")
        require(key.matches(Regex("[0-9a-f]{64}")))
        val bytes = AtomicFile(File(catalogs, key)).readFully()
        check(hash(bytes) == key)
        return SetIndex.read(JSONObject(bytes.decodeToString())).also {
            loaded = it
            digest = key
        }
    }

    private fun storeIndex(index: SetIndex): String {
        if (loaded === index) return checkNotNull(digest)
        val bytes = index.json().toString().encodeToByteArray()
        val key = hash(bytes)
        AtomicFile(File(catalogs, key)).replace(bytes)
        return key
    }

    fun read(): SavedDraft {
        val raw = try {
            file.openRead().use { it.readBytes() }
        } catch (e: java.io.FileNotFoundException) {
            if (file.baseFile.exists()) throw e else return SavedDraft()
        }
        val obj = JSONObject(raw.toString(Charsets.UTF_8))
        val lines = obj.getJSONArray("lines")
        return SavedDraft(
            loadIndex(obj),
            (0 until lines.length()).map { DraftLine.read(lines.getJSONObject(it)) },
            obj.getString("id"),
            obj.getBoolean("pending"),
            obj.getString("preferredLanguage"),
            obj.optJSONArray("retired")?.let { cards ->
                (0 until cards.length()).map { Card.read(cards.getJSONObject(it)) }.associateBy(Card::id)
            }.orEmpty(),
            obj.optString("collectionId").takeIf { it.isNotEmpty() }?.let(UUID::fromString)
        )
    }

    fun write(data: SavedDraft) {
        val key = data.index?.let(::storeIndex)
        val bytes = JSONObject().put("catalog", key)
            .put("id", data.id).put("pending", data.pending)
            .put("preferredLanguage", data.preferredLanguage)
            .put("collectionId", data.collectionId?.toString())
            .put("retired", JSONArray(data.retired.values.map(Card::json)))
            .put("lines", JSONArray(data.lines.map(DraftLine::json))).toString().toByteArray(Charsets.UTF_8)
        file.replace(bytes)
        // Publish the pointer before retiring old files. An interrupted switch
        // leaves the previous draft and its entire catalog readable.
        if (key != digest || data.index !== loaded) {
            loaded = data.index
            digest = key
            catalogs.listFiles()?.filter { it.name != key }?.forEach { it.delete() }
        }
    }

    private fun AtomicFile.replace(bytes: ByteArray) {
        val out = startWrite()
        try {
            out.write(bytes)
        } catch (e: Exception) {
            failWrite(out)
            throw e
        }
        finishWrite(out)
        check(readFully().contentEquals(bytes))
    }
}

internal object Matcher {
    fun norm(value: String) = Normalizer.normalize(value.trim(), Normalizer.Form.NFKC).lowercase(Locale.ROOT)

    fun language(value: String): String? = norm(value).takeIf {
        it.isNotEmpty() && it.codePointCount(0, it.length) <= 64 && it.none(Char::isISOControl)
    }

    private val padding = Regex("^0+(?=[0-9])")
    fun number(value: String) = norm(value).trimStart('#').replace(padding, "")

    private fun prefer(rows: List<Card>, preferred: String): List<Card> =
        rows.groupBy { it.number }.values.map { choices ->
            choices.firstOrNull { it.language == preferred }
                ?: choices.firstOrNull { it.language == "en" } ?: choices.first()
        }

    fun manual(index: SetIndex, input: String, preferred: String): List<Card> {
        val query = norm(input)
        if (query.isBlank()) return emptyList()
        return prefer(index.matching(query), preferred)
    }

    fun recognized(index: SetIndex, footer: String, title: String, preferred: String): List<Card> {
        // Use the numerator in old printed numbers like "020/280". Do not strip
        // suffixes or treat the denominator, years, and promo IDs as a best guess.
        val tokens = Regex("""(?<![\p{L}\d/])(\d{1,5}[a-z]?[★*]?)(?![\p{L}\d])""", RegexOption.IGNORE_CASE)
            .findAll(footer.replace(Regex("""/\s*\d+"""), "/"))
            .map { number(it.groupValues[1]) }.toSet()
        val byNumber = tokens.flatMap(index::numbered)
        val titleLines = if (preferred in setOf("en", "de")) {
            title.lineSequence().map(::norm).toSet()
        } else {
            emptySet()
        }
        val byTitle = if (titleLines.isEmpty()) {
            emptyList()
        } else {
            index.cards.filter {
                norm(it.name) in titleLines || norm(it.displayName) in titleLines
            }
        }
        val titleNumbers = byTitle.map(Card::number).toSet()
        val intersection = byNumber.filter { it.number in titleNumbers }
        val matches = when {
            intersection.isNotEmpty() -> intersection
            byNumber.isEmpty() -> byTitle
            byTitle.isEmpty() -> byNumber
            else -> (byNumber + byTitle).distinctBy(Card::id)
        }
        return prefer(matches, preferred)
    }

    fun localized(index: SetIndex, reference: Card, language: String, finish: String): Card =
        index.numbered(reference.number).firstOrNull {
            it.number == reference.number && it.name == reference.name && it.language == language &&
                finish in it.finishes
        } ?: reference
}
