package io.sleeveleaf.collection

import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.sleeveleaf.scanner.MainActivity
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.UiLanguage
import io.sleeveleaf.scanner.UiLocalization
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CollectionNavigationDeviceTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    @Test fun tabsExposeAccessibleSelectionAndStartInCollection() {
        val collection = compose.activity.getString(R.string.collection_tab)
        val scanner = compose.activity.getString(R.string.scanner_tab)
        val sync = compose.activity.getString(R.string.sync_tab)
        val collectionTab = compose.onNode(hasText(collection) and isSelectable())
        collectionTab.assertIsSelected()
        compose.onNodeWithText(sync).performClick().assertIsSelected()
        compose.onNodeWithText(scanner).performClick().assertIsSelected()
        collectionTab.performClick().assertIsSelected()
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
