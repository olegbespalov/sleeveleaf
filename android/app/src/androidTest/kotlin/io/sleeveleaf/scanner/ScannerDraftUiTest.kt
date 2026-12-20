package io.sleeveleaf.scanner

import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ScannerDraftUiTest {
    @get:Rule val ui = createAndroidComposeRule<MainActivity>()

    @Test fun pairedPhoneLoadsASetDirectlyAndUnpairedPhoneUsesSync() {
        var loads = 0
        var openedSync = false
        fun show(paired: Boolean) = ui.runOnUiThread {
            ui.activity.setContent {
                MaterialTheme {
                    Column {
                        ScannerHeader(
                            ScannerScreen(busy = false, operational = true),
                            paired,
                            false,
                            openSync = { openedSync = true },
                            load = { loads++ },
                            scan = {},
                            manual = {},
                            send = {}
                        )
                    }
                }
            }
        }
        show(true)
        ui.onNodeWithText(ui.activity.getString(R.string.connect_phone)).assertDoesNotExist()
        ui.onNodeWithText(ui.activity.getString(R.string.app_name)).assertDoesNotExist()
        ui.onNodeWithText(ui.activity.getString(R.string.scan_load)).performClick()
        assertEquals(1, loads)
        show(false)
        ui.onNodeWithText(ui.activity.getString(R.string.scan_load)).assertDoesNotExist()
        ui.onNodeWithText(ui.activity.getString(R.string.connect_phone)).performClick()
        assertEquals(true, openedSync)
    }

    @Test fun retiredPrintingShowsItsLastLabelAndAllowsManualRepair() {
        val old = Card("old", "7a", "Lantern", null, "en", listOf("foil"))
        val index = SetIndex("abc", "Sky", listOf(old))
        val draft = SavedDraft(index, listOf(DraftLine("old", "de", "foil", 3)))
            .refreshed(index.copy(cards = listOf(old.copy(id = "new"))))
        var edited = -1
        ui.runOnUiThread {
            ui.activity.setContent {
                MaterialTheme { ScannerDraftList(draft, false, { _, _ -> }, { edited = it }, {}, {}) }
            }
        }
        ui.onNodeWithText("Lantern", substring = true).assertExists()
        ui.onNodeWithText(ui.activity.getString(R.string.scan_printing_missing)).assertExists()
        ui.onNodeWithText(ui.activity.getString(R.string.edit)).performClick()
        assertEquals(0, edited)
    }

    @Test fun largeBatchComposesRowsOnDemandAndEditsTheVisiblePosition() {
        val lines = List(1000) { DraftLine("card-$it", "en", "foil", 1) }
        val cards = lines.map { Card(it.printing, it.printing, "Kite", null, "en", listOf("foil")) }
        val draft = SavedDraft(SetIndex("abc", "Sky", cards), lines)
        var edited = -1
        ui.runOnUiThread {
            ui.activity.setContent {
                MaterialTheme {
                    ScannerDraftList(draft, false, { _, _ -> }, { edited = it }, {}, {})
                }
            }
        }
        val last = ui.onNodeWithText("card-999", substring = true)
        last.assertDoesNotExist()
        ui.onNode(hasScrollToIndexAction()).performScrollToIndex(lines.size)
        last.assertExists()
        ui.onAllNodesWithText(ui.activity.getString(R.string.edit)).onLast().performClick()
        assertEquals(999, edited)
    }
}
