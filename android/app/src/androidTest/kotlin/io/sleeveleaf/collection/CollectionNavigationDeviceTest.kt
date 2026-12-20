package io.sleeveleaf.collection

import android.content.res.Configuration
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModelProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.sleeveleaf.scanner.LibraryNavigation
import io.sleeveleaf.scanner.MainActivity
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.UiLanguage
import io.sleeveleaf.scanner.UiLocalization
import io.sleeveleaf.scanner.scaled
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CollectionNavigationDeviceTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    @Test fun albumPercentReservesZeroAndOneHundredForEmptyAndFullSets() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val english = UiLocalization.localizedContext(context, UiLanguage.English).resources
        assertEquals("0%", english.albumPercent(0, 3000))
        assertEquals("<0.1%", english.albumPercent(1, 3000))
        assertEquals("0.1%", english.albumPercent(1, 2000))
        assertEquals("99.9%", english.albumPercent(999, 1000))
        assertEquals(">99.9%", english.albumPercent(2999, 3000))
        assertEquals("100%", english.albumPercent(3000, 3000))
        for (language in listOf(UiLanguage.German, UiLanguage.Russian)) {
            val resources = UiLocalization.localizedContext(context, language).resources
            assertEquals("<0,1 %", resources.albumPercent(1, 3000))
            assertEquals("12,5 %", resources.albumPercent(1, 8))
            assertEquals(">99,9 %", resources.albumPercent(2999, 3000))
        }
    }

    @Test fun editFailureUsesTheInterfaceLanguageOnAGermanSystem() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val configuration = Configuration(context.resources.configuration).apply { setLocale(Locale.GERMAN) }
        val system = context.createConfigurationContext(configuration)
        val expected = compose.activity.getString(R.string.edit_failed)
        assertEquals(expected, editFailureMessage(system))
    }

    @Test fun tabsExposeAccessibleSelectionAndStartInCollection() {
        val collection = compose.activity.getString(R.string.collection_tab)
        val scanner = compose.activity.getString(R.string.scanner_tab)
        val sync = compose.activity.getString(R.string.sync_tab)
        val skip = compose.activity.getString(R.string.skip_setup)
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasText(skip) or hasText(collection)).fetchSemanticsNodes().isNotEmpty()
        }
        if (compose.onAllNodes(hasText(skip)).fetchSemanticsNodes().isNotEmpty()) {
            compose.onNodeWithText(skip).performClick()
        }
        val collectionTab = compose.onNode(hasText(collection) and isSelectable())
        collectionTab.assertIsSelected()
        compose.onNodeWithContentDescription(sync).performClick()
        compose.onNodeWithText(sync).assertExists()
        compose.onNodeWithContentDescription(compose.activity.getString(R.string.back_library)).performClick()
        collectionTab.assertIsSelected()
        compose.onNode(hasText(compose.activity.getString(R.string.decks_tab)) and isSelectable())
            .performClick().assertIsSelected()
        compose.onNode(hasText(scanner) and isSelectable()).performClick().assertIsSelected()
        compose.activityRule.scenario.recreate()
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasText(scanner) and isSelectable()).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNode(hasText(scanner) and isSelectable()).assertIsSelected()
        collectionTab.performClick().assertIsSelected()
    }

    @Test fun navigationKeepsAllFourTouchTargetsOnNarrowScreensWithLargeText() {
        val locale = mutableStateOf(UiLanguage.English)
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        compose.runOnUiThread {
            val model = ViewModelProvider(compose.activity)[CollectionPairingModel::class.java]
            compose.activity.setContent {
                val resources = UiLocalization.localizedContext(context, locale.value).resources
                CompositionLocalProvider(LocalResources provides resources) {
                    MaterialTheme(typography = MaterialTheme.typography.scaled(140)) {
                        Box(Modifier.width(320.dp)) {
                            LibraryNavigation(model, null, false, {}, false) { _, _, _ -> }
                        }
                    }
                }
            }
        }
        for (language in UiLanguage.entries) {
            compose.runOnIdle { locale.value = language }
            val resources = UiLocalization.localizedContext(context, language).resources
            for (id in listOf(R.string.collection_tab, R.string.sets_tab, R.string.decks_tab, R.string.scanner_tab)) {
                val label = resources.getString(id)
                val size = compose.onNode(
                    hasText(label) and isSelectable()
                ).assertIsDisplayed().fetchSemanticsNode().size
                val minimum = with(compose.density) { 48.dp.roundToPx() }
                assertTrue("$label $size", minOf(size.width, size.height) >= minimum)
            }
        }
    }

    @Test fun navigationAndCollectionEmptyStatesAreLocalized() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val expected = mapOf(
            UiLanguage.English to listOf(
                "Collection",
                "Scanner",
                "Sync",
                "Your synced collection is empty.",
                "No cards match your search and filters."
            ),
            UiLanguage.German to listOf(
                "Sammlung",
                "Scanner",
                "Sync",
                "Deine synchronisierte Sammlung ist leer.",
                "Keine Karten passen zu deiner Suche und den Filtern."
            ),
            UiLanguage.Russian to listOf(
                "Коллекция",
                "Сканер",
                "Синхронизация",
                "Синхронизированная коллекция пуста.",
                "По этому запросу и фильтрам ничего не найдено."
            )
        )
        val labels = listOf(
            R.string.collection_tab,
            R.string.scanner_tab,
            R.string.sync_tab,
            R.string.collection_empty,
            R.string.collection_no_matches
        )
        for ((language, strings) in expected) {
            val resources = UiLocalization.localizedContext(context, language).resources
            assertEquals(strings, labels.map(resources::getString))
        }
    }
}
