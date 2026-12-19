package io.sleeveleaf.collection

import androidx.activity.compose.setContent
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import io.sleeveleaf.scanner.MainActivity
import io.sleeveleaf.scanner.R
import java.text.NumberFormat
import java.util.UUID
import kotlinx.coroutines.flow.asFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class CollectionEditorUiTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val filename = "editor-${UUID.randomUUID()}.db"
    private val database = CollectionSnapshotDatabase(context, filename)
    private val repository = SqliteCollectionRepository(database)

    @Before fun open() {
        fun fixture(name: String) = instrumentation.context.assets.open("$name.json").use { it.readBytes() }
        val manifest = fixture("manifest")
        val source = Json.decodeFromString<Message<Manifest>>(manifest.decodeToString()).body.source
        runBlocking {
            repository.install(source, manifest, listOf(fixture("chunk-0"), fixture("chunk-1")).asFlow())
        }
        compose.runOnUiThread {
            val model = CollectionPairingModel(compose.activity.application, repository)
            compose.activity.setContent {
                MaterialTheme { CollectionScreen(model) {} }
            }
        }
        waitFor(label(R.string.collection_search))
    }

    @After fun close() {
        compose.runOnUiThread { compose.activity.setContent {} }
        compose.waitForIdle()
        database.close()
        context.deleteDatabase(filename)
    }

    private fun label(id: Int) = compose.activity.getString(id)

    private fun waitFor(text: String) {
        compose.waitUntil(10_000) { compose.onAllNodes(hasText(text)).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test fun changingSortKeepsTheSelectedTokenFilterAndCollectionTotals() {
        compose.onNodeWithText(label(R.string.gallery_filters)).performClick()
        compose.onNodeWithText(label(R.string.gallery_rarity)).performScrollTo().performClick()
        compose.onNodeWithText(label(R.string.filter_tokens)).performClick()
        compose.onNodeWithText(label(R.string.gallery_done)).performClick()
        waitFor("Blue Gate")
        compose.onNodeWithText(label(R.string.sort_recent)).performClick()
        compose.onNodeWithText(label(R.string.sort_name)).performClick()
        compose.onNodeWithText(label(R.string.filter_tokens)).assertExists()
        compose.onNodeWithText(label(R.string.sort_name)).assertExists()
        compose.onNodeWithText(compose.activity.getString(R.string.collection_copies, 8)).assertExists()
        compose.onNodeWithText("Paper Sail").assertDoesNotExist()
        compose.onNodeWithText("Blue Gate").assertExists()
    }

    @Test fun setAlbumKeepsProgressWhenSummaryShortcutsNarrowTheGallery() {
        compose.runOnUiThread {
            val model = CollectionPairingModel(compose.activity.application, repository)
            compose.activity.setContent {
                MaterialTheme { CollectionScreen(model, sets = true) {} }
            }
        }
        waitFor(label(R.string.sets_search))
        compose.onNodeWithText(label(R.string.sets_search)).performTextInput("GRD")
        compose.onNodeWithText("Paper Garden").performClick()
        waitFor(label(R.string.sort_number))
        val locale = compose.activity.resources.configuration.locales[0]
        val percent = NumberFormat.getPercentInstance(locale).format(0.1)
        val progress = compose.activity.getString(R.string.album_progress, 1, 10, percent)
        val foils = compose.activity.getString(R.string.gallery_foils, 2)
        compose.onNodeWithText(progress).assertExists()
        compose.onNodeWithText(foils).performClick()
        compose.onNodeWithText(label(R.string.gallery_summary)).performClick()
        val creature = compose.activity.getString(R.string.gallery_count, label(R.string.type_creature), 4)
        compose.onNodeWithText(creature).performClick()
        waitFor("Papiersegel")
        compose.onNodeWithText(progress).assertExists()
        compose.onNodeWithText(foils).assertExists()
        compose.onNodeWithText(compose.activity.getString(R.string.collection_copies, 4)).assertExists()
        compose.onNodeWithText(label(R.string.sets_back)).performClick()
        waitFor(label(R.string.sets_search))
        compose.onNodeWithText("GRD").assertExists()
    }

    @Test fun removingLastFoilRequiresConfirmationWithDeckImpact() {
        compose.onNodeWithText(label(R.string.collection_search)).performTextInput("Binder B")
        waitFor("Papiersegel")
        compose.waitUntil(10_000) { compose.onAllNodes(hasText("Papiersegel")).fetchSemanticsNodes().size == 1 }
        compose.onNodeWithText("Papiersegel").performClick()
        waitFor(label(R.string.edit_remove))
        compose.onNodeWithContentDescription(label(R.string.edit_minus)).performScrollTo().performClick()
        compose.onNode(isDialog()).assertExists()
        compose.onNodeWithText(label(R.string.edit_decks)).assertExists()
        compose.onNodeWithText(compose.activity.getString(R.string.edit_confirm, 1)).assertExists()
        compose.onNodeWithText(label(R.string.cancel)).performClick()
        assertEquals(0, runBlocking { repository.pending.first().size })
        compose.onNodeWithContentDescription(label(R.string.add_one)).performClick()
        waitFor(label(R.string.edit_local))
        assertEquals(2, runBlocking { repository.pending.first().single().desired })
    }

    @Test fun addingWithoutASetAppearsInOfflineGallery() {
        compose.onNodeWithText(label(R.string.manual_add)).performClick()
        compose.onNodeWithText(label(R.string.edit_name)).performTextInput("Paper Bell")
        compose.onNodeWithText(label(R.string.edit_number)).performTextInput("7a")
        compose.onNodeWithText(label(R.string.edit_language)).performTextInput("de")
        compose.onNodeWithText(label(R.string.edit_save)).performClick()
        waitFor(compose.activity.getString(R.string.edit_pending, 1))
        compose.onNodeWithText(label(R.string.collection_search)).performTextInput("Paper Bell")
        waitFor("Paper Bell")
        val add = runBlocking { repository.pending.first().single().edit.change }
        assertEquals(Change.Add(ManualCard("Paper Bell", "de", Finish.NONFOIL, 1, collectorNumber = "7a")), add)
    }
}
