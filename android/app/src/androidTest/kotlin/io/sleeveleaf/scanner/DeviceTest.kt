package io.sleeveleaf.scanner

import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.drawable.AdaptiveIconDrawable
import android.os.Build
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.util.Base64
import java.util.Locale
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class DeviceTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test fun changedCatalogKeepsMissingPrintingForRepairAndPreservesPendingRequest() {
        val old = Card("old", "007a", "Lantern", null, "en", listOf("foil"))
        val other = old.copy(id = "other", number = "8")
        val index = SetIndex("grd", "Garden", listOf(old, other))
        val next = index.copy(cards = listOf(other, old.copy(id = "new")))
        val lines = listOf(DraftLine("old", "de", "foil", 3), DraftLine("other", "en", "foil", 1))
        val draft = SavedDraft(index, lines)
        val file = File(context.cacheDir, UUID.randomUUID().toString()).apply { mkdirs() }
        try {
            val path = File(file, "draft")
            DraftFile(path).write(draft.refreshed(next).refreshed(next))
            val restored = DraftFile(path).read()
            assertEquals(old, restored.retired["old"])
            assertEquals(lines, restored.lines)
            assertFalse(restored.canSend)
            assertTrue(restored.refreshed(index).canSend)
            val changed = index.copy(cards = listOf(old.copy(finishes = listOf("nonfoil")), other))
            assertFalse(draft.refreshed(changed).canSend)
            val retry = restored.copy(pending = true)
            assertTrue(retry.canSend)
            assertEquals(draft.payload().toString(), retry.payload().toString())
        } finally {
            file.deleteRecursively()
        }
    }

    @Test fun scannerChecksEncodedByteSizeBeforeOpeningTheConnection() {
        val rows = List(1000) { DraftLine(UUID.randomUUID().toString(), "あ".repeat(64), "nonfoil", 1) }
        val draft = SavedDraft(SetIndex("abc", "Sky", emptyList()), rows)
        assertTrue(draft.payload().toString().length < 256 * 1024)
        assertThrows(BatchTooLarge::class.java) { draft.requestBytes() }
        val smaller = draft.copy(lines = rows.take(500))
        assertEquals(smaller.payload().toString(), smaller.requestBytes().decodeToString())
    }

    @Test fun appNameIsTheSameInEveryLanguage() {
        for (language in UiLanguage.entries) {
            val localized = UiLocalization.localizedContext(context, language)
            assertEquals("sleeveleaf", localized.getString(context.applicationInfo.labelRes))
        }
    }

    @Test fun launcherUsesTheAdaptiveBrandIcon() {
        val info = context.applicationInfo
        assertEquals(R.mipmap.ic_launcher, info.icon)
        val icon = info.loadIcon(context.packageManager)
        assertTrue(icon is AdaptiveIconDrawable)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            assertNotNull((icon as AdaptiveIconDrawable).monochrome)
        }
    }

    @Test fun englishResourcesOnGermanAndJapaneseSystems() {
        for (locale in listOf(Locale.GERMAN, Locale.JAPANESE)) {
            val configuration = Configuration(context.resources.configuration).apply { setLocale(locale) }
            val system = context.createConfigurationContext(configuration)
            val resources = UiLocalization.localizedContext(system).resources
            assertEquals("Scan card", resources.getString(R.string.scan))
            assertEquals("1 card ready", resources.getQuantityString(R.plurals.draft_count, 1, 1))
            assertEquals("3 cards ready", resources.getQuantityString(R.plurals.draft_count, 3, 3))
        }
    }

    @Test fun selectedLanguageUsesLocalizedStringsAndPluralRules() {
        val german = UiLocalization.localizedContext(context, UiLanguage.German).resources
        assertEquals("Karte scannen", german.getString(R.string.scan))
        assertEquals("1 Karte bereit", german.getQuantityString(R.plurals.draft_count, 1, 1))
        assertEquals("3 Karten bereit", german.getQuantityString(R.plurals.draft_count, 3, 3))

        val russian = UiLocalization.localizedContext(context, UiLanguage.Russian).resources
        assertEquals("Сканировать карту", russian.getString(R.string.scan))
        for ((count, label) in listOf(21 to "карта готова", 22 to "карты готовы", 25 to "карт готово")) {
            assertEquals("$count $label", russian.getQuantityString(R.plurals.draft_count, count, count))
        }
    }

    @Test fun largeCaptureCombinesRotationAndDownsampling() {
        val raw = Bitmap.createBitmap(3072, 2048, Bitmap.Config.ARGB_8888)
        val image = boundedCapture(raw, 90)
        try {
            assertTrue(raw.isRecycled)
            assertEquals(2048, image.height)
            assertTrue(image.width in 1365..1366)
            assertTrue(boundedCapture(image, 0) === image)
        } finally {
            image.recycle()
        }
    }

    @Test fun bundledOcrReadsTheCollectorNumberOnDevice() {
        val bitmap = Bitmap.createBitmap(700, 980, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bitmap)
        canvas.drawColor(Color.WHITE)
        val ink = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.BLACK
            typeface = Typeface.create("sans-serif", Typeface.BOLD)
            textSize = 46f
        }
        canvas.drawText("Paper Lantern", 60f, 130f, ink)
        canvas.drawText("0047a/260  DEM JP", 50f, 930f, ink)
        val card = Card("ja-47a", "47a", "Paper Lantern", "紙のランタン", "ja", listOf("nonfoil"))
        try {
            val index = SetIndex("demo", "Paper Garden", listOf(card))
            Ocr(context).use { reader ->
                val timings = listOf("ja", "ja", "ja", "de", "ja").map { language ->
                    val start = System.nanoTime()
                    assertEquals(listOf(card), reader.read(bitmap, index, language))
                    (System.nanoTime() - start) / 1_000_000
                }
                Log.i("SleeveleafPerf", "OCR milliseconds (first, warm, warm, German, English) $timings")
            }
        } finally {
            bitmap.recycle()
        }
    }

    @Test fun bundledOcrOnCardReferenceScansWhenProvided() {
        val fixtures = listOf("en", "de").map { language ->
            language to File(context.cacheDir, "qa-card-$language.jpg")
        }
        val ready = fixtures.all { (_, file) -> file.isFile && file.length() > 0 }
        if (InstrumentationRegistry.getArguments().getString("referenceScans") == "true") {
            assertTrue(ready)
        } else {
            assumeTrue(ready)
        }
        try {
            for ((language, file) in fixtures) {
                val bitmap = checkNotNull(BitmapFactory.decodeFile(file.path))
                val localTitle = if (language == "de") "Lufteinsatzeinheit" else null
                val card = Card("ref-1", "1", "Air Response Unit", localTitle, language, listOf("nonfoil"))
                try {
                    val hits = Ocr(context).use {
                        it.read(bitmap, SetIndex("dft", "Aetherdrift", listOf(card)), language)
                    }
                    assertEquals(listOf(card), hits)
                } finally {
                    bitmap.recycle()
                }
            }
        } finally {
            fixtures.forEach { (_, file) -> file.delete() }
        }
    }

    @Test fun upgradingAnEmbeddedDraftKeepsTheReceiptAndReusesTheCatalog() {
        val dir = File(context.cacheDir, UUID.randomUUID().toString()).apply { mkdirs() }
        val file = File(dir, "draft.json")
        val card = Card("a", "1", "Kite", null, "en", listOf("foil"))
        val index = SetIndex("abc", "Sky", listOf(card))
        val row = DraftLine(card.id, "en", "foil", 2)
        val draft = SavedDraft(index, listOf(row), pending = true)
        try {
            file.writeText(
                JSONObject().put("index", index.json()).put("lines", JSONArray().put(row.json()))
                    .put("id", draft.id).put("pending", true).put("preferredLanguage", "en").toString()
            )
            val store = DraftFile(file)
            assertEquals(draft, store.read())
            store.write(draft)
            assertFalse(file.readText().contains(card.name))
            val catalog = dir.walk().single { it.isFile && it != file }
            assertTrue(catalog.setLastModified(1000000))
            val reopened = DraftFile(file)
            val retry = reopened.read()
            assertEquals(draft, retry)
            reopened.write(retry)
            assertEquals(1000000L, catalog.lastModified())
            val next = SavedDraft(index.copy(code = "xyz"))
            reopened.write(next)
            assertEquals(next, DraftFile(file).read())
            assertFalse(catalog.exists())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test fun pairedLanDeliveryKeepsOutboxUntilAcknowledgedAndDeduplicates() {
        val encoded = InstrumentationRegistry.getArguments().getString("pairing")
        assumeTrue(!encoded.isNullOrBlank())
        val raw = String(Base64.getUrlDecoder().decode(encoded))
        val peer = PairClient(Pairing.parse(raw))
        val index = peer.index()
        val p = index.cards.first { it.language == "ja" && "foil" in it.finishes }
        val file = File(context.cacheDir, "device-test-draft.json")
        val store = DraftFile(file)
        val batch = SavedDraft(
            index,
            listOf(DraftLine(p.id, "ja", "foil", 2)),
            id = UUID.randomUUID().toString(),
            pending = true
        )
        try {
            store.write(batch)
            assertFalse(peer.send(store.read()))
            assertTrue(store.read().pending)
            assertTrue(peer.send(store.read()))
            assertEquals(batch.lines, store.read().lines)
        } finally {
            file.delete()
        }
    }
}
