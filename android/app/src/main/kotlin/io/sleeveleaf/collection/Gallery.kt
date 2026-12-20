package io.sleeveleaf.collection

import java.text.Normalizer
import kotlinx.serialization.Serializable

internal enum class CardOrder(val sql: String) {
    RECENT("local_order DESC, added IS NULL, added DESC"),
    OLDEST("local_order IS NULL AND added IS NULL, local_order IS NOT NULL, local_order, added"),
    NUMBER("number IS NULL, number"),
    NAME("name"),
    YEAR_DESC("year IS NULL, year DESC"),
    YEAR_ASC("year IS NULL, year"),
    MOST("copies DESC"),
    FEWEST("copies"),
    PRICE_ASC("price IS NULL, price"),
    PRICE_DESC("price IS NULL, price DESC")
}

internal enum class Facet { UNIVERSE, SET, LANGUAGE, TYPE, RARITY, COLOR, FACTION, YEAR, ARTIST }

@Serializable
internal data class GalleryQuery(
    val search: String = "",
    val set: String? = null,
    val language: String? = null,
    val foilsOnly: Boolean = false,
    val filters: Map<Facet, String> = emptyMap(),
    val order: CardOrder = CardOrder.RECENT,
    // Collection can filter by one set without adopting album tie-breaks.
    val album: String? = null,
    val deck: String? = null,
    val properties: Properties = Properties()
) {
    fun selected(facet: Facet) = when (facet) {
        Facet.SET -> set
        Facet.LANGUAGE -> language
        else -> filters[facet]
    }

    fun select(facet: Facet, value: String?, options: GalleryOptions): GalleryQuery {
        if (facet == Facet.SET) return copy(set = value)
        if (facet == Facet.LANGUAGE) return copy(language = value)
        val next = if (value == null) filters - facet else filters + (facet to value)
        val clearSet = facet == Facet.UNIVERSE && set != null && set.lowercase() !in options.compatibleSets(value)
        val compatible = if (facet == Facet.TYPE) properties.compatible(options.propertiesFor(value)) else properties
        return copy(filters = next, set = if (clearSet) null else set, properties = compatible)
    }
}

internal data class OwnedSet(
    val code: String,
    val name: String,
    val year: Int?,
    val owned: Int,
    val size: Int?,
    val universes: Set<String>,
    val estimate: Estimate? = null
) {
    val completion get() = size?.takeIf { it > 0 }?.let { owned.toDouble() / it }
}

internal enum class SetOrder { NAME, YEAR_DESC, YEAR_ASC, MOST_COMPLETE, LEAST_COMPLETE }

internal fun List<OwnedSet>.browse(search: String, universe: String?, order: SetOrder): List<OwnedSet> {
    val needle = search.trim()
    val byName = compareBy<OwnedSet>({ it.name.lowercase() }, { it.code })
    val sort = when (order) {
        SetOrder.NAME -> byName
        SetOrder.YEAR_DESC -> compareByDescending<OwnedSet> { it.year }
        SetOrder.YEAR_ASC -> compareBy<OwnedSet> { it.year == null }.thenBy { it.year }
        SetOrder.MOST_COMPLETE -> compareByDescending<OwnedSet> { it.completion }
        SetOrder.LEAST_COMPLETE -> compareBy<OwnedSet> { it.completion == null }.thenBy { it.completion }
    }
    return filter {
        (universe == null || universe in it.universes) &&
            (it.code.contains(needle, ignoreCase = true) || it.name.contains(needle, ignoreCase = true))
    }.sortedWith(sort.then(byName))
}

internal data class GalleryOptions(
    val albums: List<OwnedSet>,
    val unique: Int,
    val copies: Long,
    val foils: Long,
    val counts: Map<Facet, Map<String, Long>>,
    val choices: Map<Facet, Set<String>>,
    val properties: Map<String?, PropertyChoices> = emptyMap(),
    val estimate: Estimate? = null
) {
    fun propertiesFor(type: String?) = properties[type] ?: PropertyChoices()

    val sets get() = albums.map { it.code }
    val languages get() = choices[Facet.LANGUAGE].orEmpty().toList()

    fun compatibleSets(universe: String?) = albums.filter {
        universe == null || universe in it.universes
    }.map { it.code }
}

// Keep each label whole, even if it contains punctuation or shares a prefix with another label.
internal fun facetKey(facet: Facet, value: String): String {
    val normalized = Normalizer.normalize(value.trim(), Normalizer.Form.NFKC).lowercase()
    return "\u001f${facet.name}:${normalized.replace("\u001f", "")}\u001f"
}

internal fun Position.facets(): Map<Facet, Set<String>> {
    val colors = gallery?.colors?.toSet()
    val types = gallery?.types.orEmpty().toSet()
    val universe = gallery?.universe ?: "unknown"
    return mapOf(
        Facet.UNIVERSE to if (universe == "magic" || universe == "unknown") {
            setOf(universe)
        } else {
            setOf(universe, "crossovers")
        },
        Facet.LANGUAGE to setOf(key.language),
        Facet.TYPE to when {
            types.isEmpty() -> setOf("unknown")
            "instant" in types || "sorcery" in types -> types + "spells"
            else -> types
        },
        Facet.RARITY to setOf(if (gallery?.token == true) "token" else gallery?.rarity ?: "unknown"),
        Facet.COLOR to when (colors?.size) {
            null -> setOf("unknown")
            0 -> setOf("colorless")
            1 -> colors
            else -> colors + "multicolor"
        },
        Facet.YEAR to setOfNotNull(releaseYear?.toString()),
        Facet.ARTIST to gallery?.artists.orEmpty().toSet(),
        Facet.FACTION to gallery?.factions.orEmpty().toSet().ifEmpty { setOf("") }
    )
}

private class AlbumBuilder(val code: String) {
    private val estimate = EstimateBuilder()
    var name: String? = null
    var year: Int? = null
    var size: Int? = null
    private val numbers = mutableSetOf<String>()
    private val unnumbered = mutableSetOf<String>()
    private val eligible = mutableSetOf<String>()
    private var legacy = false
    private var savedOwned: Int? = null
    val universes = mutableSetOf<String>()

    fun add(position: Position, worlds: Set<String>) {
        estimate.add(position)
        name = name ?: position.setName
        year = year ?: position.gallery?.setYear
        size = size ?: position.setSize?.takeIf { it > 0 }
        val number = position.collectorNumber
        if (number == null) {
            unnumbered.add(position.groupId)
        } else {
            numbers.add(number)
            if (position.gallery?.countsForProgress == true) eligible.add(number)
        }
        // Older snapshots report the numerator, but no eligibility per number.
        // Pending copies reuse eligibility only for an exact number in the snapshot.
        if (position.gallery == null && position.setSize != null) {
            legacy = true
            savedOwned = savedOwned ?: position.setOwned
        }
        universes.addAll(worlds)
    }

    fun build(): OwnedSet {
        val total = size
        val confirmed = if (legacy) savedOwned else eligible.size
        val progress = confirmed?.takeIf { total != null && it in 0..total }
        return OwnedSet(
            code,
            name ?: code.uppercase(),
            year,
            progress ?: (numbers.size + unnumbered.size),
            total.takeIf { progress != null },
            universes,
            estimate.build()
        )
    }
}

// Consume the cursor once. Retain only distinct keys and totals, never the entire snapshot.
internal fun Sequence<Position>.summarize(): GalleryOptions {
    val unique = mutableSetOf<Pair<String?, String>>()
    val albums = sortedMapOf<String, AlbumBuilder>()
    val choices = mutableMapOf<Facet, MutableSet<String>>()
    val counts = mutableMapOf<Facet, MutableMap<String, Long>>()
    val properties = mutableMapOf<String?, PropertyChoices>()
    val estimate = EstimateBuilder()
    var copies = 0L
    var foils = 0L
    for (p in this) {
        properties.include(p)
        estimate.add(p)
        val code = p.set?.lowercase()
        val number = p.collectorNumber
        unique.add(if (code != null && number != null) code to number else null to p.groupId)
        copies += p.quantity
        if (p.key.finish != Finish.NONFOIL) foils += p.quantity
        val facets = p.facets()
        if (code != null) albums.getOrPut(code) { AlbumBuilder(code) }.add(p, facets.getValue(Facet.UNIVERSE))
        for ((facet, labels) in facets) {
            choices.getOrPut(facet) { sortedSetOf() }.addAll(labels)
            if (facet !in summaryFacets) continue
            val totals = counts.getOrPut(facet) { mutableMapOf() }
            for (label in labels) {
                if (facet == Facet.COLOR && labels.size > 1 && label != "multicolor") continue
                if (facet == Facet.TYPE && label in listOf("instant", "sorcery")) continue
                totals[label] = (totals[label] ?: 0L) + p.quantity
            }
        }
    }
    return GalleryOptions(
        albums.values.map {
            it.build()
        },
        unique.size,
        copies,
        foils,
        counts,
        choices,
        properties,
        estimate.build()
    )
}

internal val summaryFacets = listOf(Facet.TYPE, Facet.RARITY, Facet.COLOR, Facet.LANGUAGE)
