package io.sleeveleaf.collection

import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class GalleryTest {
    @Test fun summaryRoundTripPreservesLargePricesAndFaceSpecificChoices() {
        val face = Face(types = listOf("creature"), subtypes = listOf("Kite"), toughness = "*")
        val item = cards.first().copy(
            quantity = 2,
            gallery = checkNotNull(cards.first().gallery).copy(types = listOf("creature")),
            details = CardDetails(
                faces = listOf(face),
                quote = Quote(Long.MAX_VALUE, "2026-01-01", "cardmarket", "EUR")
            )
        )
        val options = sequenceOf(item).summarize()
        val saved = Json.decodeFromString<GalleryOptions>(Json.encodeToString(options))
        assertEquals(options, saved)
        assertEquals(setOf("Kite"), saved.propertiesFor(null).subtypes)
        assertTrue(saved.propertiesFor("creature").combat)
        assertEquals(Long.MAX_VALUE.toBigInteger() * 2.toBigInteger(), saved.estimate?.cents)
    }

    private val cards = listOf("chunk-0", "chunk-1").flatMap { name ->
        val raw = checkNotNull(javaClass.getResourceAsStream("/$name.json")).use { it.readBytes() }
        Json.decodeFromString<List<Position>>(raw.decodeToString())
    }

    @Test fun summaryUsesCopiesAndCountsMulticolorAndTokensOnlyOnce() {
        val summary = cards.asSequence().summarize()
        assertEquals(4, summary.unique)
        assertEquals(8L, summary.copies)
        assertEquals(2L, summary.foils)
        assertEquals(mapOf("creature" to 6L, "artifact" to 4L, "unknown" to 2L), summary.counts[Facet.TYPE])
        assertEquals(mapOf("rare" to 4L, "token" to 2L, "unknown" to 2L), summary.counts[Facet.RARITY])
        assertEquals(mapOf("multicolor" to 4L, "colorless" to 2L, "unknown" to 2L), summary.counts[Facet.COLOR])
        assertEquals(2L, summary.counts[Facet.LANGUAGE]?.get("ancient greek"))
        val dual = checkNotNull(cards.first().gallery).copy(types = listOf("instant", "sorcery", "instant"))
        val spells = sequenceOf(cards.first().copy(gallery = dual)).summarize()
        assertEquals(2L, spells.counts[Facet.TYPE]?.get("spells"))
    }

    @Test fun universeChangeOnlyClearsAnIncompatibleSet() {
        val options = cards.asSequence().summarize()
        val query = GalleryQuery("Binder", "grd", "de", true, mapOf(Facet.COLOR to "blue"), CardOrder.NAME)
        assertEquals("grd", query.select(Facet.UNIVERSE, "magic", options).set)
        val changed = query.select(Facet.UNIVERSE, "crossovers", options)
        assertEquals(query.copy(set = null, filters = query.filters + (Facet.UNIVERSE to "crossovers")), changed)
        assertEquals(listOf("rvr"), options.compatibleSets("godzilla"))
    }

    @Test fun unverifiedNumbersCannotIncreaseKnownCompletionOrReplaceLegacyProgress() {
        val complete = cards.first().copy(setSize = 1, setOwned = 1)
        val pending = complete.copy(collectorNumber = "999", gallery = null, setSize = null, setOwned = null)
        val current = sequenceOf(pending, complete).summarize().albums.single()
        assertEquals(1, current.owned)
        assertEquals(1.0, checkNotNull(current.completion), 0.0)

        val legacy = complete.copy(gallery = null, setSize = 10, setOwned = 1)
        val extra = legacy.copy(collectorNumber = "100")
        val saved = sequenceOf(legacy, extra, pending).summarize().albums.single()
        assertEquals(1, saved.owned)
        assertEquals(0.1, checkNotNull(saved.completion), 0.0)
        val uncertain = sequenceOf(legacy.copy(setOwned = null), pending).summarize().albums.single()
        assertEquals(2, uncertain.owned)
        assertNull(uncertain.completion)
        val partial = sequenceOf(legacy.copy(setSize = null), pending).summarize().albums.single()
        assertEquals(2, partial.owned)
        assertNull(partial.completion)
    }

    @Test fun incompleteSetsCountUnnumberedGroupsSeparatelyFromPrintedNumbers() {
        val numbered = cards.first().copy(setSize = null)
        val local = numbered.copy(collectorNumber = null, groupId = "7a", gallery = null)
        val otherFinish = local.copy(key = local.key.copy(finish = Finish.FOIL))
        val another = local.copy(groupId = "local-2")
        val album = sequenceOf(numbered, local, otherFinish, another).summarize().albums.single()
        assertEquals(3, album.owned)
        assertNull(album.completion)
        val known = sequenceOf(cards.first(), local, another).summarize().albums.single()
        assertEquals(1, known.owned)
        assertEquals(0.1, checkNotNull(known.completion), 0.0)
    }

    @Test fun scrollingReadsOnlyNewRowsAndEditsRefreshTheWholeVisibleOrder() = runBlocking {
        val revisions = MutableStateFlow(0L)
        val limits = MutableStateFlow(3)
        val reads = mutableListOf<Pair<Int, Int>>()
        var data = cards.map { GalleryRow(Variant(it.groupId, it.key.language, it.key.finish), listOf(it)) }
        val results = Channel<List<GalleryRow>>()
        val window = galleryWindow(revisions, limits) { offset, limit ->
            reads.add(offset to limit)
            data.drop(offset).take(limit)
        }
        withTimeout(5_000) {
            launch { window.take(4).collect { results.send(it) } }
            assertEquals(data.take(3), results.receive())
            limits.value = 5
            assertEquals(data.take(5), results.receive())
            data = data.reversed()
            revisions.value++
            assertEquals(data.take(5), results.receive())
            limits.value = 8
            assertEquals(data, results.receive())
        }
        assertEquals(listOf(0 to 3, 3 to 2, 0 to 5, 5 to 3), reads)
    }

    @Test fun albumsCoverDistinctNumbersAcrossLanguagesAndFinishes() {
        val sets = cards.asSequence().summarize().albums
        val garden = sets.browse("gRd", null, SetOrder.NAME).single()
        assertEquals(1, garden.owned)
        assertEquals(0.1, checkNotNull(garden.completion), 0.0001)
        assertEquals(2024, garden.year)
        val river = sets.browse("RIVER", "crossovers", SetOrder.NAME).single()
        assertEquals(1, river.owned)
        assertNull(river.completion)
        val older = garden.copy(code = "abc", year = 2020, owned = 9)
        val all = sets + older
        assertEquals(listOf(older, garden, river), all.browse("", null, SetOrder.YEAR_ASC))
        assertEquals(listOf(garden, older, river), all.browse("", null, SetOrder.YEAR_DESC))
        assertEquals(listOf(older, garden, river), all.browse("", null, SetOrder.MOST_COMPLETE))
        assertEquals(listOf(garden, older, river), all.browse("", null, SetOrder.LEAST_COMPLETE))
    }
}
