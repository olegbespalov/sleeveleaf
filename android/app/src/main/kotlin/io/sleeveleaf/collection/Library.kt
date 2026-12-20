package io.sleeveleaf.collection

import java.math.BigInteger
import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.descriptors.PrimitiveKind
import kotlinx.serialization.descriptors.PrimitiveSerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder

@Serializable
internal data class Library(val decks: Map<String, String>, val market: String, val history: List<Chunk>)

@Serializable
internal data class CardDetails(
    val faces: List<Face> = emptyList(),
    val rules: List<Rule> = emptyList(),
    val costs: List<String> = emptyList(),
    val artists: List<Credit> = emptyList(),
    val keywords: List<String> = emptyList(),
    val mana: Double? = null,
    val reprints: List<String> = emptyList(),
    val linked: List<String> = emptyList(),
    val decks: List<String> = emptyList(),
    val quote: Quote? = null
)

@Serializable
internal data class Rule(val text: String, val heading: String? = null)

@Serializable
internal data class Credit(val name: String, val face: String? = null)

@Serializable
internal data class Face(
    val name: String? = null,
    val line: String? = null,
    val types: List<String> = emptyList(),
    val subtypes: List<String> = emptyList(),
    val power: String? = null,
    val toughness: String? = null
)

@Serializable
internal data class Quote(val cents: Long, val date: String, val market: String, val currency: String)

private object CentsSerializer : KSerializer<BigInteger> {
    override val descriptor = PrimitiveSerialDescriptor("TotalCents", PrimitiveKind.STRING)
    override fun deserialize(decoder: Decoder) = decoder.decodeString().toBigInteger()
    override fun serialize(encoder: Encoder, value: BigInteger) = encoder.encodeString(value.toString())
}

@Serializable
internal data class Estimate(
    val quote: Quote,
    @Serializable(with = CentsSerializer::class) val cents: BigInteger,
    val priced: Long,
    val total: Long
)

internal class EstimateBuilder {
    private var total = 0L
    private var priced = 0L
    private var cents = BigInteger.ZERO
    private var basis: Quote? = null

    fun add(position: SummaryRow) {
        total += position.quantity
        val quote = position.quote ?: return
        val previous = basis
        require(previous == null || previous.market == quote.market && previous.currency == quote.currency)
        basis = quote
        priced += position.quantity
        cents += quote.cents.toBigInteger() * position.quantity.toBigInteger()
    }

    fun build() = basis?.let { Estimate(it, cents, priced, total) }
}

@Serializable
internal data class ActivityRecord(
    val id: Long,
    val time: String,
    val undone: Boolean,
    val positions: Int,
    val counts: BatchCounts
)

@Serializable
internal data class BatchCounts(
    val copies: Long,
    val foils: Long,
    @SerialName("unique_cards") val unique: Long,
    val tokens: Long,
    @SerialName("instants_or_sorceries") val spells: Long,
    @SerialName("unknown_type") val unknownType: Long,
    @SerialName("unknown_rarity") val unknownRarity: Long,
    val multicolor: Long,
    val colorless: Long,
    @SerialName("unknown_color") val unknownColor: Long,
    @SerialName("by_language") val languages: Map<String, Long>,
    @SerialName("by_type") val types: Map<String, Long>,
    @SerialName("by_rarity") val rarities: Map<String, Long>,
    @SerialName("by_color") val colors: Map<String, Long>
) {
    fun breakdown() = mapOf(
        Facet.TYPE to types - "instant" - "sorcery" + mapOf("unknown" to unknownType, "spells" to spells),
        Facet.RARITY to rarities + mapOf("unknown" to unknownRarity, "token" to tokens),
        Facet.COLOR to colors + mapOf("unknown" to unknownColor, "multicolor" to multicolor, "colorless" to colorless),
        Facet.LANGUAGE to languages
    ).mapValues { (_, entries) -> entries.filterValues { it > 0 } }
}

internal data class FaceSection(
    val name: String,
    val printedName: String?,
    val cost: String?,
    val face: Face?,
    val rules: List<Rule>
)

// Empty rules may be absent from the source. Never zip the rules with the face list.
internal fun CardDetails.sections(name: String, printedName: String? = null): Pair<List<FaceSection>, List<Rule>> {
    val names = name.split(" // ")
    val printed = printedName?.split(" // ")?.takeIf { it.size == names.size && it.none(String::isBlank) }
    val ordered = faces.size == names.size && faces.all { it.name == null }
    val sections = names.mapIndexed { index, title ->
        val unique = names.count { it == title } == 1
        val face = when {
            ordered -> faces[index]
            unique -> faces.singleOrNull { it.name == title }
            else -> null
        }
        val cost = costs.takeIf { it.size == names.size }?.get(index)?.takeIf { it.isNotBlank() }
        val matched = rules.filter { (names.size == 1 && it.heading == null) || (unique && it.heading == title) }
        FaceSection(title, printed?.get(index), cost, face, matched)
    }
    return sections to (rules - sections.flatMap { it.rules }.toSet())
}
