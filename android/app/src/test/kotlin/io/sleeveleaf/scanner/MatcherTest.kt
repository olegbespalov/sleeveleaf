package io.sleeveleaf.scanner

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class MatcherTest {
    private val catalog = SetIndex(
        "demo",
        "Paper Garden",
        listOf(
            Card("en-47a", "47a", "Paper Lantern", null, "en", listOf("nonfoil", "foil")),
            Card("ja-47a", "47a", "Paper Lantern", "紙のランタン", "ja", listOf("nonfoil", "foil")),
            Card("de-47a", "47a", "Paper Lantern", "Papierlaterne", "de", listOf("nonfoil", "foil")),
            Card("en-48", "48", "Winter Lantern", null, "en", listOf("nonfoil")),
            Card("en-260", "260", "Cedar Grove", null, "en", listOf("nonfoil"))
        )
    )

    @Test fun manualSearchKeepsNumberPriorityAndPrefersTheRequestedLocalization() {
        val title = Card("numeric", "49", "47a", null, "en", listOf("nonfoil"))
        val other = title.copy(id = "padded", number = "047a", name = "Other")
        val index = catalog.copy(cards = catalog.cards + title + other)
        val results = Matcher.manual(index, " #0047A ", "de")
        assertEquals(listOf("de-47a", "padded"), results.map { it.id })
        assertEquals("ja-47a", Matcher.manual(catalog, "paper lantern", "ja").single().id)
        assertEquals(listOf("47a", "48"), Matcher.manual(catalog, "LanTern", "de").map { it.number })
        assertEquals("de-47a", Matcher.manual(catalog, "papier", "en").single().id)
        assertTrue(Matcher.manual(catalog, "47", "en").isEmpty())
    }

    @Test fun collectorNumberWorksWithoutReadingTheTitle() {
        assertEquals("ja-47a", Matcher.recognized(catalog, "0047a/260 DEM JP", "紙のランタン", "ja").single().id)
        assertTrue(Matcher.recognized(catalog, "0047", "", "ja").isEmpty())
    }

    @Test fun flaggedAmbiguityRequiresSelection() {
        assertEquals(
            setOf("47a", "48"),
            Matcher.recognized(catalog, "0047a 48", "", "ja")
                .map(Card::number).toSet()
        )
    }

    @Test fun titlesAssistInEnglishAndGerman() {
        assertEquals("de-47a", Matcher.recognized(catalog, "blurred", "Papierlaterne", "de").single().id)
        assertTrue(Matcher.recognized(catalog, "", "紙のランタン", "ja").isEmpty())
        assertEquals("ja-47a", Matcher.manual(catalog, "紙のランタン", "ja").single().id)
    }

    @Test fun manualLanguageIsIndependentOfTheReferencePrinting() {
        assertEquals("ancient greek", Matcher.language(" Ancient Greek "))
        assertEquals("ja-47a", Matcher.localized(catalog, catalog.cards.first(), "ja", "foil").id)
        assertEquals("en-47a", Matcher.localized(catalog, catalog.cards.first(), "ancient greek", "foil").id)
    }
}
