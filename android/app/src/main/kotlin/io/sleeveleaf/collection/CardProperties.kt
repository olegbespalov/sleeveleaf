package io.sleeveleaf.collection

import android.database.sqlite.SQLiteDatabase
import java.text.Normalizer
import kotlinx.serialization.Serializable

private val whitespace = Regex("[\\s\\p{Z}]+")
internal fun normalized(value: String) =
    Normalizer.normalize(value, Normalizer.Form.NFKC).lowercase().trim().replace(whitespace, " ")

private fun token(label: String) = "\u001f${normalized(label).replace("\u001f", "")}\u001f"

internal fun numeric(value: String): Double? {
    if (!value.endsWith('½')) return value.replace(',', '.').toDoubleOrNull()?.takeIf { it.isFinite() }
    val whole = value.dropLast(1).trimStart('+', '-').ifEmpty { "0" }.toDoubleOrNull() ?: return null
    return (whole + 0.5) * if (value.startsWith('-')) -1 else 1
}

private fun String?.variable() = this != null && ('*' in this || '?' in this)

@Serializable
internal data class Bounds(val low: String = "", val high: String = "", val variable: Boolean = false) {
    val active get() = variable || low.isNotBlank() || high.isNotBlank()

    fun valid(mana: Boolean = false): Boolean {
        val min = if (low.isBlank()) null else numeric(low) ?: return false
        val max = if (high.isBlank()) null else numeric(high) ?: return false
        return (min == null || max == null || min <= max) && (!mana || (min ?: 0.0) >= 0 && (max ?: 0.0) >= 0)
    }
}

@Serializable
internal data class Properties(
    val rules: String = "",
    val subtype: String? = null,
    val keyword: String? = null,
    val mana: Bounds = Bounds(),
    val power: Bounds = Bounds(),
    val toughness: Bounds = Bounds()
) {
    val active get() = rules.isNotBlank() || subtype != null || keyword != null ||
        mana.active || power.active || toughness.active

    fun compatible(options: PropertyChoices) = copy(
        subtype = subtype?.takeIf { it in options.subtypes },
        keyword = keyword?.takeIf { it in options.keywords },
        mana = if (options.mana) mana else Bounds(),
        power = if (options.combat) power else Bounds(),
        toughness = if (options.combat) toughness else Bounds()
    )

    // The subquery is correlated with one printing, and all face predicates share one row.
    fun predicate(type: String?, args: MutableList<String>): String {
        val terms = mutableListOf("f.slot = $ACTIVE_SLOT", "f.printing_id = p.printing_id")
        fun condition(sql: String, value: String) {
            terms.add(sql)
            args.add(value)
        }
        fun bounds(column: String, range: Bounds) {
            if (range.variable) {
                terms.add("f.${column}_variable = 1")
                return
            }
            numeric(range.low)?.let { condition("f.$column >= ?", it.toString()) }
            numeric(range.high)?.let { condition("f.$column <= ?", it.toString()) }
        }
        if (rules.isNotBlank()) condition("instr(f.rules, ?) > 0", normalized(rules))
        keyword?.let { condition("instr(f.keywords, ?) > 0", token(it)) }
        if (type != null && (subtype != null || power.active || toughness.active)) {
            condition("instr(f.types, ?) > 0", token(type))
        }
        subtype?.let { condition("instr(f.subtypes, ?) > 0", token(it)) }
        bounds("mana", mana)
        bounds("power", power)
        bounds("toughness", toughness)
        return "EXISTS (SELECT 1 FROM card_face f WHERE ${terms.joinToString(" AND ")})"
    }
}

@Serializable
internal data class PropertyChoices(
    val subtypes: MutableSet<String> = sortedSetOf(),
    val keywords: MutableSet<String> = sortedSetOf(),
    var combat: Boolean = false,
    var mana: Boolean = false
)

private fun Face.labels() = if ("instant" in types || "sorcery" in types) types + "spells" else types

internal fun MutableMap<String, PropertyChoices>.include(position: Position, types: Set<String>) {
    val details = position.details ?: return
    for (type in types + "") {
        val choices = getOrPut(type) { PropertyChoices() }
        choices.keywords.addAll(details.keywords)
        if (details.mana != null) choices.mana = true
        for (face in details.faces) {
            if (type.isNotEmpty() && type !in face.labels()) continue
            choices.subtypes.addAll(face.subtypes)
            if (type != "land" && (face.power != null || face.toughness != null)) choices.combat = true
        }
    }
}

internal fun SQLiteDatabase.indexFaces(slot: Int, row: Position) {
    val details = row.details ?: return
    val keywords = details.keywords.joinToString("", transform = ::token)
    val rules = details.rules.joinToString("\u001f") { normalized(it.text) }
    for ((index, face) in details.faces.ifEmpty { listOf(Face()) }.withIndex()) {
        execSQL(
            "INSERT OR IGNORE INTO card_face VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            arrayOf<Any?>(
                slot, row.key.printingId, index, rules, keywords, details.mana,
                face.labels().joinToString("", transform = ::token),
                face.subtypes.joinToString("", transform = ::token),
                face.power?.let(::numeric), face.toughness?.let(::numeric),
                if (face.power.variable()) 1 else 0, if (face.toughness.variable()) 1 else 0
            )
        )
    }
}
