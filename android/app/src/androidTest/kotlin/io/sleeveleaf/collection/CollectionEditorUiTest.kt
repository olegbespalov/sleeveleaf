package io.sleeveleaf.collection

import android.graphics.Bitmap
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.res.imageResource
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeLeft
import androidx.compose.ui.test.swipeRight
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.SdkSuppress
import androidx.test.platform.app.InstrumentationRegistry
import io.sleeveleaf.scanner.LibraryNavigation
import io.sleeveleaf.scanner.MainActivity
import io.sleeveleaf.scanner.OwnedCopies
import io.sleeveleaf.scanner.R
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.MessageDigest
import java.text.NumberFormat
import java.util.UUID
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.asFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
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

    @Composable
    private fun TestGallery(model: CollectionPairingModel, sets: Boolean = false) {
        val snapshot = model.repository.confirmed.collectionState()?.getOrNull() ?: return
        Column {
            if (sets) SetsScreen(model, snapshot) {} else GalleryScreen(model, snapshot, {})
        }
    }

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
                MaterialTheme { TestGallery(model) }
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

    @Test fun manualEntrySurvivesFailedSaveAndRetriesOnce() {
        val gate = CompletableDeferred<Unit>()
        var attempts = 0
        val delayed = object : CollectionRepository by repository {
            override suspend fun enqueue(edit: Edit) {
                if (++attempts == 1) {
                    gate.await()
                    error("Storage unavailable")
                }
                repository.enqueue(edit)
            }
        }
        compose.runOnUiThread {
            val model = CollectionPairingModel(compose.activity.application, delayed)
            compose.activity.setContent { MaterialTheme { TestGallery(model) } }
        }
        waitFor(label(R.string.collection_search))
        compose.onNodeWithContentDescription(label(R.string.manual_add)).performClick()
        compose.onNodeWithText(label(R.string.edit_name)).performTextInput("Paper Bell")
        compose.onNodeWithText(label(R.string.edit_language)).performTextInput("de")
        val save = compose.onNodeWithText(label(R.string.edit_add_collection))
        save.performClick()
        save.assertIsNotEnabled()
        gate.complete(Unit)
        waitFor(label(R.string.edit_failed))
        compose.onNodeWithText("Paper Bell").assertExists()
        save.performClick()
        compose.waitUntil(10_000) { compose.onAllNodes(isDialog()).fetchSemanticsNodes().isEmpty() }
        assertEquals(1, runBlocking { repository.pending.first().size })
        assertEquals(2, attempts)
    }

    @Test fun scannerReviewShowsOfflineCountsAndLocationsForOnlyTheSelectedNumber() {
        fun show(number: String) {
            compose.runOnUiThread {
                compose.activity.setContent {
                    MaterialTheme {
                        Column { OwnedCopies(repository, "GRD", number) }
                    }
                }
            }
        }
        show("7a")
        waitFor(compose.activity.getString(R.string.scan_owned, 4))
        compose.onNodeWithText("Binder B", substring = true).assertExists()
        compose.onNodeWithText("Box A", substring = true).assertExists()
        show("007a")
        waitFor(compose.activity.getString(R.string.scan_owned, 0))
        compose.onNodeWithText("Binder B", substring = true).assertDoesNotExist()
    }

    @SdkSuppress(minSdkVersion = 28)
    @Test
    fun summaryShowsTheGoldRareBadgeBesideItsCount() {
        compose.onNodeWithText(label(R.string.gallery_summary)).performClick()
        val rare = compose.activity.getString(R.string.gallery_count, label(R.string.rarity_rare), 4)
        val pixels = compose.onNodeWithText(rare).performScrollTo().captureToImage().toPixelMap()
        val gold = (0 until pixels.height).any { y ->
            (0 until pixels.width).any { x ->
                val color = pixels[x, y]
                color.red > color.green && color.green > color.blue + 0.2f
            }
        }
        assertTrue("Rare count has no gold badge", gold)
    }

    @Test fun galleryBadgesIdentifyTheVariantAndAllItsTypes() {
        compose.onNodeWithContentDescription(label(R.string.gallery_sort)).assertExists()
        compose.onNodeWithText(label(R.string.collection_search)).performTextInput("Binder B")
        val foil = hasText("Papiersegel") and hasContentDescription(label(R.string.foil))
        compose.waitUntil(10_000) { compose.onAllNodes(foil).fetchSemanticsNodes().size == 1 }
        val count = compose.activity.getString(R.string.collection_copies, 1)
        compose.onNode(
            foil and hasContentDescription(count) and hasContentDescription(label(R.string.rarity_rare)) and
                hasContentDescription(label(R.string.type_artifact)) and
                hasContentDescription(label(R.string.type_creature))
        ).assertExists()
        compose.onNode(foil and hasText(label(R.string.foil), substring = true)).assertDoesNotExist()
        compose.onNodeWithText(label(R.string.collection_search)).performTextReplacement("Binder C")
        val etched = hasText("Papiersegel") and hasContentDescription(label(R.string.etched))
        compose.waitUntil(10_000) { compose.onAllNodes(etched).fetchSemanticsNodes().size == 1 }
        compose.onNode(foil).assertDoesNotExist()
    }

    @Test fun galleryShowsTheQuotedCurrencyWithoutAPerCopyCaption() {
        compose.runOnUiThread {
            compose.activity.setContent {
                MaterialTheme {
                    Column {
                        UnitPrice(Quote(155, "2024-01-02", "cardmarket", "EUR"))
                        UnitPrice(Quote(420, "2024-01-02", "scryfall", "USD"))
                    }
                }
            }
        }
        val format = NumberFormat.getNumberInstance(compose.activity.resources.configuration.locales[0])
        format.minimumFractionDigits = 2
        val euro = compose.activity.getString(R.string.price_amount, "€", format.format(1.55))
        compose.onNodeWithText(euro).assertExists()
        val dollar = compose.activity.getString(R.string.price_amount, "$", format.format(4.2))
        compose.onNodeWithText(dollar).assertExists()
    }

    @Test fun galleryOpensCardsBeforeSummaryIsReady() {
        val delayed = object : CollectionRepository by repository {
            override val galleryOptions = MutableSharedFlow<GalleryOptions>()
        }
        compose.runOnUiThread {
            val model = CollectionPairingModel(compose.activity.application, delayed)
            compose.activity.setContent {
                MaterialTheme { TestGallery(model) }
            }
        }
        waitFor("Paper Sail")
        compose.onNodeWithText("Paper Sail").performClick()
        waitFor(label(R.string.edit_remove))
    }

    @Test fun swipingAcrossPagesKeepsOrderAndBackRestoresTheGallery() {
        runBlocking {
            val card = repository.gallery(GalleryQuery(), 0, 1).first().single().positions.first()
            val positions = (1..51).map { i ->
                card.copy(
                    key = card.key.copy(printingId = "id-$i"),
                    name = "Test $i",
                    printedName = null,
                    groupId = "group-$i",
                    collectorNumber = i.toString(),
                    lastAddedAt = (100 - i).toLong()
                )
            }
            val raw = Json.encodeToString(positions).encodeToByteArray()
            val chunk = Chunk(raw.size, positions.size, MessageDigest.getInstance("SHA-256").digest(raw).toHexString())
            val source = checkNotNull(repository.confirmed.first()).source
            val header = Message(Protocol.V1, Manifest(source, "pages", positions.size, listOf(chunk)))
            repository.install(source, Json.encodeToString(header).encodeToByteArray(), listOf(raw).asFlow())
        }
        waitFor("Test 1")
        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(50)
        compose.onNodeWithText("Test 50").performClick()
        waitFor(label(R.string.card_next))
        compose.onRoot().performTouchInput { swipeLeft() }
        waitFor("Test 51")
        compose.onRoot().performTouchInput { swipeLeft() }
        compose.onNodeWithText("Test 51").assertExists()
        compose.onRoot().performTouchInput { swipeRight() }
        waitFor("Test 50")
        compose.onNodeWithContentDescription(label(R.string.collection_back)).performClick()
        waitFor("Test 50")
        compose.onNodeWithText("Test 1").assertDoesNotExist()
    }

    private fun browseLibrary() {
        compose.runOnUiThread {
            val model = CollectionPairingModel(compose.activity.application, repository)
            compose.activity.setContent {
                MaterialTheme {
                    Column {
                        val snapshot = repository.confirmed.collectionState()?.getOrNull()
                        if (snapshot != null) LibraryNavigation(model, snapshot, false, {}, false) { _, _, _ -> }
                    }
                }
            }
        }
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasContentDescription(label(R.string.quick_search))).fetchSemanticsNodes().isNotEmpty()
        }
    }

    @Test fun galleryAlignsEachSplitNameWithItsOwnCost() {
        val card = runBlocking {
            repository.gallery(GalleryQuery(language = "en", set = "grd"), 0, 1)
                .first().single().positions.single()
        }.copy(
            name = "High // Low",
            printedName = "Hoch // Tief",
            details = CardDetails(costs = listOf("{1}{R}", "{U}"))
        )
        compose.runOnUiThread {
            compose.activity.setContent {
                MaterialTheme {
                    Column { GalleryTitle(card, ImageBitmap.imageResource(R.drawable.card_symbols)) }
                }
            }
        }
        fun bounds(text: String) = compose.onNodeWithText(text, useUnmergedTree = true)
            .fetchSemanticsNode().boundsInRoot
        val top = bounds("Hoch")
        val bottom = bounds("Tief")
        val red = bounds("{1}{R}")
        val blue = bounds("{U}")
        assertTrue(top.bottom <= bottom.top)
        assertTrue(red.left >= top.right && red.center.y in top.top..top.bottom)
        assertTrue(blue.left >= bottom.right && blue.center.y in bottom.top..bottom.bottom)
        assertEquals(red.right, blue.right, 1f)
        compose.onNodeWithText("Hoch // Tief").assertDoesNotExist()
    }

    @Test fun cardDetailsDrawSymbolsInFaceCostsAndRules() {
        val card = runBlocking {
            repository.gallery(GalleryQuery(language = "en", set = "grd"), 0, 1)
                .first().single().positions.single()
        }
        val details = CardDetails(
            costs = listOf("{1}{R}", "{U}"),
            rules = listOf(Rule("Pay {G} or {unknown}.", "Dawn"), Rule("Shared {R/U}"))
        )
        compose.runOnUiThread {
            compose.activity.setContent {
                MaterialTheme {
                    Column { PrintedDetails(card.copy(name = "Dawn // Dusk", details = details)) }
                }
            }
        }

        // Inline text retains its source as a fallback, so text matchers alone cannot detect missing icons.
        fun checkInk(label: String, matches: (Color) -> Boolean) {
            val pixels = compose.onNodeWithText(label, substring = true).captureToImage().toPixelMap()
            val found = (0 until pixels.height).any { y ->
                (0 until pixels.width).any { x -> matches(pixels[x, y]) }
            }
            assertTrue("Missing symbol in $label", found)
        }
        fun red(c: Color) = c.red > 0.8f && c.green < 0.7f && c.blue < 0.6f
        fun blue(c: Color) = c.blue > 0.85f && c.red < 0.75f
        checkInk("Dawn", ::red)
        checkInk("Dusk", ::blue)
        checkInk("{unknown}") { it.green > 0.8f && it.red < 0.75f && it.blue < 0.75f }
        checkInk("Shared", ::red)
        checkInk("Shared", ::blue)
    }

    @Test fun deckFiltersAndActivityUseSeparateQuantities() {
        runBlocking {
            val card = repository.gallery(GalleryQuery(language = "en", set = "grd"), 0, 1)
                .first().single().positions.single()
            val deck = UUID.randomUUID().toString()
            val details = CardDetails(
                rules = listOf(Rule("Sail {Q}")),
                decks = listOf(deck),
                quote = Quote(155, "2024-01-02", "cardmarket", "EUR")
            )
            val cards = listOf(card.copy(inDeck = true, details = details))
            val batch = ActivityRecord(
                5,
                "2024-01-02",
                true,
                1,
                BatchCounts(
                    3, 3, 1, 0, 0, 0, 0, 3, 0, 0, mapOf("de" to 3), mapOf("creature" to 3),
                    mapOf("rare" to 3), emptyMap()
                )
            )
            fun descriptor(raw: ByteArray) =
                Chunk(raw.size, 1, MessageDigest.getInstance("SHA-256").digest(raw).toHexString())
            val raw = Json.encodeToString(cards).encodeToByteArray()
            val history = Json.encodeToString(listOf(batch)).encodeToByteArray()
            val library = Library(mapOf(deck to "Evening"), "cardmarket", listOf(descriptor(history)))
            val source = checkNotNull(repository.confirmed.first()).source
            val header = Message(Protocol.V1, Manifest(source, "library", 1, listOf(descriptor(raw)), library))
            repository.install(source, Json.encodeToString(header).encodeToByteArray(), listOf(raw, history).asFlow())
        }
        browseLibrary()
        compose.onNodeWithText(label(R.string.decks_tab)).performClick()
        waitFor("Evening")
        compose.onNodeWithText("Evening").performClick()
        waitFor("Cardmarket Trend · 2024-01-02")
        compose.onNodeWithText(label(R.string.gallery_filters)).performClick()
        compose.onNodeWithText(label(R.string.card_properties)).performClick()
        compose.onNodeWithText(label(R.string.card_rules)).performTextInput("absent")
        compose.onNodeWithText(label(R.string.prop_apply)).performClick()
        waitFor(label(R.string.collection_no_matches))
        compose.onNodeWithText(compose.activity.getString(R.string.collection_copies, 2)).assertExists()
        compose.onNodeWithContentDescription(label(R.string.nav_more)).performClick()
        compose.onNodeWithText(label(R.string.activity_tab)).performClick()
        waitFor(label(R.string.activity_undone))
        compose.onNodeWithText(compose.activity.getString(R.string.collection_copies, 3)).assertExists()
    }

    @Test fun tabsAndSyncRestoreAnOpenCardWithoutSendingAnEdit() {
        browseLibrary()
        compose.onNodeWithText(label(R.string.collection_search)).performTextInput("Binder B")
        compose.waitUntil(10_000) { compose.onAllNodes(hasText("Papiersegel")).fetchSemanticsNodes().size == 1 }
        compose.onNodeWithText("Papiersegel").performClick()
        waitFor(label(R.string.edit_remove))
        compose.onNodeWithContentDescription(label(R.string.add_one)).performScrollTo().performClick()
        waitFor(label(R.string.edit_local))
        compose.onNode(hasText(label(R.string.sets_tab)) and isSelectable()).performClick().assertIsSelected()
        waitFor(label(R.string.sets_search))
        compose.onNode(hasText(label(R.string.collection_tab)) and isSelectable()).performClick().assertIsSelected()
        waitFor(label(R.string.edit_local))
        compose.onNodeWithContentDescription(label(R.string.sync_tab)).performClick()
        waitFor(label(R.string.sync_ready))
        assertTrue(runBlocking { !repository.pending.first().single().sent })
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        waitFor(label(R.string.edit_local))
        compose.onNodeWithContentDescription(label(R.string.collection_back)).performClick()
        waitFor("Binder B")
    }

    @Test fun emptyResultsCanBeClearedWithoutChangingSort() {
        compose.onNodeWithText(label(R.string.sort_recent)).performClick()
        compose.onNodeWithText(label(R.string.sort_name)).performClick()
        compose.onNodeWithText(label(R.string.collection_search)).performTextInput("no such printing")
        waitFor(label(R.string.reset_search))
        compose.onNodeWithText(label(R.string.reset_search)).performScrollTo().performClick()
        waitFor("Blue Gate")
        compose.onNodeWithText(label(R.string.sort_name)).assertExists()
    }

    @Test fun quickSearchOpensTheExactCachedLanguageWithoutAPreview() {
        browseLibrary()
        compose.onNodeWithContentDescription(label(R.string.quick_search)).performClick()
        waitFor(label(R.string.quick_hint))
        compose.onNodeWithText(label(R.string.quick_hint)).performTextInput("grd 7a")
        val etched = hasText("Papiersegel") and hasText(label(R.string.etched), substring = true) and
            hasAnyAncestor(isDialog())
        compose.waitUntil(10_000) { compose.onAllNodes(etched).fetchSemanticsNodes().isNotEmpty() }
        compose.onNode(etched).performClick()
        waitFor(label(R.string.edit_remove))
        compose.onNodeWithText(compose.activity.getString(R.string.collection_location, "Binder C")).assertExists()
    }

    @Test fun searchReturnsToSameQueryThenRestoresFilteredCollection() {
        browseLibrary()
        compose.onNodeWithText(label(R.string.collection_search)).performTextInput("Binder B")
        compose.onNodeWithContentDescription(label(R.string.quick_search)).performClick()
        compose.onNodeWithText(label(R.string.quick_hint)).performTextInput("grd 7a")
        val etched = hasText("Papiersegel") and hasText(label(R.string.etched), substring = true) and
            hasAnyAncestor(isDialog())
        compose.waitUntil(10_000) { compose.onAllNodes(etched).fetchSemanticsNodes().isNotEmpty() }
        compose.onNode(etched).performClick()
        waitFor(label(R.string.edit_remove))
        compose.onNodeWithContentDescription(label(R.string.back_library)).performClick()
        waitFor("grd 7a")
        compose.waitUntil(10_000) { compose.onAllNodes(etched).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText(label(R.string.cancel)).performClick()
        waitFor("Binder B")
    }

    @Test fun quickSearchSwitchesAlbumsEvenWithDetailsOpen() {
        browseLibrary()
        fun openAlbum(code: String, title: String) {
            compose.onNodeWithContentDescription(label(R.string.quick_search)).performClick()
            waitFor(label(R.string.quick_hint))
            compose.onNodeWithText(label(R.string.quick_hint)).performTextInput(code)
            val album = hasText(title) and hasAnyAncestor(isDialog())
            compose.waitUntil(10_000) { compose.onAllNodes(album).fetchSemanticsNodes().isNotEmpty() }
            compose.onNode(album).performClick()
            waitFor(title)
        }
        openAlbum("grd", "Paper Garden")
        waitFor("Paper Sail")
        compose.onNodeWithText("Paper Sail").performClick()
        waitFor(label(R.string.edit_remove))
        openAlbum("rvr", "Quiet River")
        waitFor("Blue Gate")
        compose.onNodeWithText(label(R.string.edit_remove)).assertDoesNotExist()
    }

    @Test fun removalAndSyncIdentifyTwoPositionsWithTheSameVisibleLabels() {
        val positions = runBlocking {
            repository.gallery(GalleryQuery(set = "rvr"), 0, 10).first().single().positions
        }
        val source = runBlocking { checkNotNull(repository.confirmed.first()).source }
        compose.runOnUiThread {
            val model = CollectionPairingModel(compose.activity.application, repository)
            compose.activity.setContent {
                MaterialTheme {
                    Column {
                        QuantityControls(model, source, positions.first(), null) {}
                        PendingChanges(model, source, busy = false)
                    }
                }
            }
        }
        compose.onNodeWithText(label(R.string.edit_remove)).performClick()
        compose.onNode(hasText(positions.first().key.printingId) and hasAnyAncestor(isDialog())).assertExists()
        compose.onNodeWithText(label(R.string.cancel)).performClick()
        runBlocking {
            for (p in positions) repository.enqueue(Edit(source, UUID.randomUUID(), p.changeTo(0)))
        }
        for (p in positions) waitFor(p.key.printingId)
        runBlocking {
            val first = checkNotNull(repository.nextForDelivery(source))
            repository.recordReply(source, EditReply(first.operationId, Outcome.Conflict(positions.first())))
            repository.markSynced(source, checkNotNull(repository.confirmed.first()).snapshotId)
        }
        waitFor(label(R.string.edit_conflict))
        for (p in positions) compose.onNodeWithText(p.key.printingId).assertExists()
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
                MaterialTheme { TestGallery(model, sets = true) }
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
        compose.onNodeWithContentDescription(label(R.string.sets_back)).performClick()
        waitFor(label(R.string.sets_search))
        compose.onNodeWithText("GRD").assertExists()
    }

    @Test fun tappingArtworkOpensAFullWidthViewerAndCloseReturnsToTheCard() {
        val source = runBlocking { requireNotNull(repository.confirmed.first()).source }
        val root = File(context.cacheDir, "zoom-test-${UUID.randomUUID()}")
        val cache = CollectionArtwork(root)
        val small = Bitmap.createBitmap(180, 252, Bitmap.Config.ARGB_8888)
        small.eraseColor(android.graphics.Color.RED)
        val jpeg = ByteArrayOutputStream().apply { small.compress(Bitmap.CompressFormat.JPEG, 92, this) }.toByteArray()
        small.recycle()
        val link = File(root, "${source.collectionId}/${source.generation}/garden-en")
        try {
            link.parentFile?.mkdirs()
            File(root, "${jpeg.sha256()}.jpg").writeBytes(jpeg)
            link.writeText(jpeg.sha256())
            val card = runBlocking {
                repository.gallery(GalleryQuery(), 0, 10).first().flatMap { it.positions }
                    .first { it.key.printingId == "garden-en" }
            }
            compose.runOnUiThread {
                compose.activity.setContent { MaterialTheme { CardPreview(cache, source, card, large = true) } }
            }
            val zoom = label(R.string.art_zoom)
            val thumbnail = hasClickAction() and SemanticsMatcher("Enlarge image") {
                it.config.getOrNull(SemanticsActions.OnClick)?.label == zoom
            }
            compose.waitUntil(10_000) { compose.onAllNodes(thumbnail).fetchSemanticsNodes().isNotEmpty() }
            val before = compose.onNode(thumbnail).fetchSemanticsNode().size
            val windowWidth = compose.onRoot().fetchSemanticsNode().size.width
            compose.onNode(thumbnail).performTouchInput { click() }
            val viewer = compose.onNodeWithContentDescription(zoom)
            val after = viewer.fetchSemanticsNode().size
            assertTrue(after.width >= windowWidth * 0.95f)
            assertTrue(after.width > before.width && after.height > before.height)
            // Compose cannot capture a dialog before API 28. Measure the painted card on the display.
            val expectedWidth = minOf(after.width, after.height * 180 / 252)
            compose.waitUntil(5_000) {
                val screen = instrumentation.uiAutomation.takeScreenshot() ?: return@waitUntil false
                try {
                    val row = IntArray(screen.width)
                    screen.getPixels(row, 0, row.size, 0, screen.height / 2, row.size, 1)
                    row.count { android.graphics.Color.red(it) > 230 && android.graphics.Color.green(it) < 25 } >=
                        expectedWidth * 0.98f
                } finally {
                    screen.recycle()
                }
            }
            compose.onNodeWithContentDescription(label(R.string.art_close)).performClick()
            compose.onNode(isDialog()).assertDoesNotExist()
            compose.onNode(thumbnail).assertExists()
        } finally {
            root.deleteRecursively()
        }
    }

    @Test fun quickAdjustmentsAndExactEntryDoNotOverwriteEachOther() {
        compose.onNodeWithText(label(R.string.collection_search)).performTextInput("Binder B")
        compose.waitUntil(10_000) { compose.onAllNodes(hasText("Papiersegel")).fetchSemanticsNodes().size == 1 }
        compose.onNodeWithText("Papiersegel").performClick()
        waitFor(label(R.string.edit_remove))
        val plus = compose.onNodeWithContentDescription(label(R.string.add_one))
        plus.performScrollTo().performClick()
        waitFor(label(R.string.edit_local))
        plus.performClick()
        val three = compose.activity.getString(R.string.edit_exact, 3)
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasContentDescription(three)).fetchSemanticsNodes().isNotEmpty()
        }
        fun enter() {
            compose.onNodeWithContentDescription(three).performClick()
            compose.onNode(androidx.compose.ui.test.hasSetTextAction()).performTextReplacement("5")
        }
        enter()
        compose.onNodeWithText(label(R.string.cancel)).performClick()
        assertEquals(3, runBlocking { repository.pending.first().single().desired })
        enter()
        compose.onNodeWithText(label(R.string.edit_save)).performClick()
        compose.waitUntil(10_000) { runBlocking { repository.pending.first().single().desired } == 5 }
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
        compose.onNodeWithContentDescription(label(R.string.manual_add)).performClick()
        compose.onNodeWithText(label(R.string.edit_name)).performTextInput("Paper Bell")
        compose.onNodeWithText(label(R.string.edit_number)).performTextInput("7a")
        compose.onNodeWithText(label(R.string.edit_language)).performTextInput("de")
        compose.onNodeWithText(label(R.string.edit_add_collection)).performClick()
        waitFor(compose.activity.getString(R.string.edit_pending, 1))
        compose.onNodeWithText(label(R.string.collection_search)).performTextInput("Paper Bell")
        waitFor("Paper Bell")
        val add = runBlocking { repository.pending.first().single().edit.change }
        assertEquals(Change.Add(ManualCard("Paper Bell", "de", Finish.NONFOIL, 1, collectorNumber = "7a")), add)
    }
}
