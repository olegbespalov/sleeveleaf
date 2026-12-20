package io.sleeveleaf.collection

import java.util.PriorityQueue
import kotlinx.serialization.Serializable
import kotlinx.serialization.Transient

@Serializable
internal sealed interface Destination {
    @Serializable
    data class Album(val code: String) : Destination

    @Serializable
    data class Deck(val id: String) : Destination

    @Serializable
    data class Card(val variant: Variant) : Destination

    @Serializable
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
    @Transient
    val collectorKey = if (set != null && number != null) normalized("$set $number") else null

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

internal const val QUICK_PAGE = 40

private data class Ranked(val score: Int, val order: Int, val hit: Hit)

internal fun navigate(
    input: String,
    cards: List<NavCard>,
    sets: List<OwnedSet>,
    decks: Map<String, String>,
    sections: Map<Int, String>,
    limit: Int = Int.MAX_VALUE,
    checkActive: () -> Unit = {}
): List<Hit> {
    require(limit > 0)
    val query = normalized(input)
    val order = compareBy<Ranked>({ it.score }, { it.hit.title }, { it.order })
    // Keep the worst retained hit at the head, preserving input order for equal titles.
    val ranked = PriorityQueue(order.reversed())
    var sequence = 0
    fun add(hit: Hit, score: Int?) {
        if (score == null) return
        val candidate = Ranked(score, sequence++, hit)
        if (ranked.size == limit) {
            if (order.compare(candidate, ranked.element()) >= 0) return
            ranked.remove()
        }
        ranked.add(candidate)
    }
    for ((id, title) in sections) {
        add(Hit(Destination.Section(id), title), rank(normalized(title), query))
    }
    if (query.isNotEmpty()) {
        for ((index, card) in cards.withIndex()) {
            if (index % 64 == 0) checkActive()
            var score = if (card.collectorKey == query) 0 else null
            for (name in card.names) {
                if (score == 0) break
                val current = rank(name, query) ?: continue
                score = minOf(current, score ?: current)
            }
            if (score != null) add(Hit(Destination.Card(card.variant), card.title, card), score)
        }
        for (album in sets) {
            checkActive()
            val score = listOf(album.code, album.name).mapNotNull { rank(normalized(it), query) }.minOrNull()
            add(Hit(Destination.Album(album.code), album.name), score)
        }
        for ((id, name) in decks) {
            checkActive()
            add(Hit(Destination.Deck(id), name), rank(normalized(name), query))
        }
    }
    checkActive()
    return ranked.sortedWith(order).map { it.hit }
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
