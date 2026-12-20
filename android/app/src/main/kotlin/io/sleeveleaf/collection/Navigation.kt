package io.sleeveleaf.collection

import kotlinx.serialization.Serializable

internal sealed interface Destination {
    data class Album(val code: String) : Destination
    data class Deck(val id: String) : Destination
    data class Card(val variant: Variant) : Destination
    data class Section(val label: Int) : Destination
}

@Serializable
internal data class NavCard(
    val variant: Variant,
    val title: String,
    val names: List<String>,
    val set: String?,
    val number: String?,
    val printing: String,
    val reference: Boolean
) {
    constructor(p: Position) : this(
        p.variant(),
        p.printedName ?: p.name,
        (p.searchNames + p.name + listOfNotNull(p.printedName))
            .map(::normalized).distinct(),
        p.set,
        p.collectorNumber,
        p.key.printingId,
        p.referenceArt
    )
}

internal data class Hit(val destination: Destination, val title: String, val card: NavCard? = null)

internal fun navigate(
    input: String,
    cards: List<NavCard>,
    sets: List<OwnedSet>,
    decks: Map<String, String>,
    sections: Map<Int, String>
): List<Hit> {
    val query = normalized(input)
    val ranked = mutableListOf<Pair<Int, Hit>>()
    fun add(hit: Hit, score: Int?) {
        if (score != null) ranked.add(score to hit)
    }
    for ((id, title) in sections) {
        add(Hit(Destination.Section(id), title), rank(normalized(title), query))
    }
    if (query.isNotEmpty()) {
        for (card in cards) {
            val exact = card.set != null && card.number != null &&
                query == normalized("${card.set} ${card.number}")
            val score = if (exact) 0 else card.names.mapNotNull { rank(it, query) }.minOrNull()
            if (score != null) add(Hit(Destination.Card(card.variant), card.title, card), score)
        }
        for (album in sets) {
            val score = listOf(album.code, album.name).mapNotNull { rank(normalized(it), query) }.minOrNull()
            add(Hit(Destination.Album(album.code), album.name), score)
        }
        for ((id, name) in decks) add(Hit(Destination.Deck(id), name), rank(normalized(name), query))
    }
    return ranked.sortedWith(compareBy({ it.first }, { it.second.title })).map { it.second }
}

private fun rank(name: String, query: String): Int? {
    if (name == query) return 0
    if (name.startsWith(query)) return 1
    if (query in name) return 2
    if (query.length !in 3..128) return null
    val limit = if (query.length < 5) 1 else 2
    if (kotlin.math.abs(name.length - query.length) > limit) return null
    var prev = IntArray(query.length + 1) { it }
    var next = IntArray(prev.size)
    for ((i, letter) in name.withIndex()) {
        next[0] = i + 1
        for (j in query.indices) {
            next[j + 1] = minOf(prev[j + 1] + 1, next[j] + 1, prev[j] + if (query[j] == letter) 0 else 1)
        }
        if (next.min() > limit) return null
        val swap = prev
        prev = next
        next = swap
    }
    return prev.last().takeIf { it <= limit }?.plus(2)
}
