package io.sleeveleaf.collection

import kotlinx.coroutines.CancellationException
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class LibraryTest {
    private val cards = checkNotNull(javaClass.getResourceAsStream("/chunk-0.json")).use {
        Json.decodeFromString<List<Position>>(it.readBytes().decodeToString())
    }

    @Test fun ambiguousRulesAndUnknownSymbolsRemainSeparate() {
        val details = CardDetails(
            faces = listOf(Face("West", "Land"), Face("East", "Artifact")),
            rules = listOf(Rule("Tap {Z}", "West"), Rule("Shared"), Rule("Other", "North")),
            costs = listOf("{2}", "")
        )
        val (sections, separate) = details.sections("East // West")
        assertEquals("{2}", sections.first().cost)
        assertEquals("Artifact", sections.first().face?.line)
        assertTrue(sections.first().rules.isEmpty())
        assertNull(sections.last().cost)
        assertEquals("Tap {Z}", sections.last().rules.single().text)
        assertEquals(listOf("Shared", "Other"), separate.map { it.text })
        assertEquals(3, details.sections("West // West").second.size)
    }

    @Test fun splitCardUsesPrintedTitlesButMatchesRulesAndTypesByEnglishName() {
        val details = CardDetails(
            faces = listOf(Face("Sea", "Land"), Face("Air", "Instant")),
            costs = listOf("{1}{U}", ""),
            rules = listOf(Rule("Sail.", "Sea"), Rule("Shared."))
        )
        val (sections, shared) = details.sections("Air // Sea", "Luft // Meer")
        assertEquals(listOf("Luft", "Meer"), sections.map { it.printedName })
        assertEquals(listOf("Instant", "Land"), sections.map { it.face?.line })
        assertEquals(listOf("{1}{U}", null), sections.map { it.cost })
        assertTrue(sections.first().rules.isEmpty())
        assertEquals("Sail.", sections.last().rules.single().text)
        assertEquals("Shared.", shared.single().text)
        val incomplete = details.copy(costs = listOf("{U}")).sections("Air // Sea", "Luft").first
        assertTrue(incomplete.all { it.printedName == null && it.cost == null })
    }

    @Test fun inlineSymbolsPreserveUnknownAndMalformedText() {
        val source = "{1}{R} {T}: Pay {W/B}{2/G}{U/P} or {X}.\n{?} {{B}} {W/W} {} {E} {unclosed {G}"
        val codes = cardSymbols(source).map { source.substring(it) }
        assertEquals(listOf("{1}", "{R}", "{T}", "{W/B}", "{2/G}", "{U/P}", "{X}", "{E}"), codes)
    }

    @Test fun boundedSearchKeepsLateExactMatchesAndCanStopMidScan() {
        val rows = List(250) { id ->
            NavCard(cards.first().copy(groupId = "g$id", name = "Test Kite", collectorNumber = id.toString()))
        } + NavCard(cards.first().copy(groupId = "exact", name = "Test"))
        fun find(limit: Int) = navigate("test", rows, emptyList(), emptyMap(), emptyMap(), limit)
        val first = find(QUICK_PAGE)
        assertEquals("exact", first.first().card?.variant?.groupId)
        assertEquals(find(Int.MAX_VALUE).take(QUICK_PAGE), first)
        var checks = 0
        assertThrows(CancellationException::class.java) {
            navigate("test", rows, emptyList(), emptyMap(), emptyMap(), QUICK_PAGE) {
                if (++checks == 2) throw CancellationException()
            }
        }
    }

    @Test fun quickSearchRanksExactVariantsWithoutDependingOnArtOrDecks() {
        val exact = cards.first()
        val fuzzy = exact.copy(name = "Papar Sail", searchNames = emptyList(), groupId = "other", collectorNumber = "7")
        val index = (listOf(fuzzy) + cards).map(::NavCard)
        fun find(text: String) = navigate(text, index, emptyList(), emptyMap(), emptyMap())
        assertEquals("other", find("Papar Sail").first().card?.variant?.groupId)
        assertEquals("other", find("grd 7").single().card?.variant?.groupId)
        assertEquals(cards.map { it.variant() }.toSet(), find("GRD 7a").map { it.card?.variant }.toSet())
        assertTrue(find("paper sal").any { it.card?.variant == exact.variant() })
        assertTrue(find("Papiersegel").any { it.card?.variant?.language == "de" })
        val hits = navigate(
            "garden",
            index,
            cards.asSequence().summarize().albums,
            mapOf("d" to "Garden"),
            mapOf(1 to "Gardens")
        )
        assertEquals(Destination.Deck("d"), hits.first().destination)
        assertTrue(hits.any { it.destination == Destination.Section(1) })
        assertTrue(hits.any { it.destination == Destination.Album("grd") })
    }

    @Test fun typeChangesClearIncompatibleFiltersAndKeepRules() {
        val face = Face(types = listOf("creature"), subtypes = listOf("Kite"), power = "1+*")
        val options = sequenceOf(cards.first().copy(details = CardDetails(faces = listOf(face)))).summarize()
        val query = GalleryQuery(properties = Properties("draw", subtype = "Kite", power = Bounds(variable = true)))
        assertEquals(query.properties, query.select(Facet.TYPE, "creature", options).properties)
        assertEquals(Properties("draw"), query.select(Facet.TYPE, "land", options).properties)
        assertFalse(options.propertiesFor("artifact").combat)
        assertEquals(-1.5, numeric("-1½"))
        assertFalse(Bounds("3", "2").valid())
        assertFalse(Bounds("-1").valid(mana = true))
    }
}
