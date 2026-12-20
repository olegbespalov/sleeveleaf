package io.sleeveleaf.scanner

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Matrix
import androidx.camera.core.ImageProxy
import androidx.core.graphics.scale
import com.google.zxing.BinaryBitmap
import com.google.zxing.MultiFormatReader
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.googlecode.tesseract.android.TessBaseAPI
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// Enter use immediately, even when the screen closed before CameraX delivered
// the frame. Only a live screen receives the decoded image or an error.
internal fun <Frame : AutoCloseable, Image> CoroutineScope.processCapture(
    frame: Frame,
    decode: (Frame) -> Image,
    deliver: (Image) -> Unit,
    failed: () -> Unit
) = launch(start = CoroutineStart.UNDISPATCHED) {
    val result = try {
        frame.use { withContext(Dispatchers.Default) { decode(it) } }
    } catch (error: CancellationException) {
        throw error
    } catch (_: Exception) {
        failed()
        return@launch
    }
    deliver(result)
}

internal fun ImageProxy.uprightBitmap(): Bitmap {
    val source = toBitmap()
    if (imageInfo.rotationDegrees == 0) return source
    val rotated = Bitmap.createBitmap(
        source,
        0,
        0,
        source.width,
        source.height,
        Matrix().apply { postRotate(imageInfo.rotationDegrees.toFloat()) },
        true
    )
    if (rotated !== source) source.recycle()
    return rotated
}

internal fun readPairing(bitmap: Bitmap): String {
    val w = bitmap.width
    val h = bitmap.height
    val pixels = IntArray(w * h)
    bitmap.getPixels(pixels, 0, w, 0, 0, w, h)
    val raw = RGBLuminanceSource(w, h, pixels)
    return MultiFormatReader().decode(BinaryBitmap(HybridBinarizer(raw))).text
}

internal class Ocr(private val context: Context) {
    fun read(bitmap: Bitmap, index: SetIndex, language: String): List<Card> {
        val models = File(context.noBackupFilesDir, "ocr")
        val dir = File(models, "tessdata").apply { mkdirs() }
        val selected = if (language == "de") "deu" else "eng"
        val target = File(dir, "$selected.traineddata")
        if (!target.exists()) {
            val partial = File(dir, "$selected.partial")
            context.assets.open("tessdata/$selected.traineddata").use { input ->
                partial.outputStream().use { input.copyTo(it) }
            }
            check(partial.renameTo(target))
        }
        val engine = TessBaseAPI()
        try {
            check(engine.init(models.absolutePath, selected))
            val singleLine = TessBaseAPI.PageSegMode.PSM_SINGLE_LINE
            val sparse = TessBaseAPI.PageSegMode.PSM_SPARSE_TEXT
            val readsTitle = language == "en" || language == "de"
            // Read the two high-contrast strips first. On modern cards the tiny
            // collector number is printed in white on the lower black border.
            val footer = cropRead(
                engine, bitmap, .054f, .929f, .48f, .974f,
                sparse, scale = 3, invert = true
            )
            val title = if (readsTitle) {
                cropRead(engine, bitmap, .08f, .049f, .82f, .104f, singleLine, scale = 2)
            } else {
                ""
            }
            val focused = Matcher.recognized(index, footer, title, language)
            if (focused.isNotEmpty()) return focused
            // Older layouts and loosely framed captures can put text elsewhere.
            val looseFooter = cropRead(engine, bitmap, 0f, .73f, 1f, 1f, sparse)
            val looseTitle = if (readsTitle) cropRead(engine, bitmap, 0f, .02f, 1f, .34f, sparse) else ""
            return Matcher.recognized(index, looseFooter, looseTitle, language)
        } finally {
            engine.recycle()
        }
    }

    private fun cropRead(
        api: TessBaseAPI,
        source: Bitmap,
        left: Float,
        top: Float,
        right: Float,
        bottom: Float,
        mode: Int,
        scale: Int = 1,
        invert: Boolean = false
    ): String {
        val x = (source.width * left).toInt()
        val y = (source.height * top).toInt()
        val w = ((right - left) * source.width).toInt().coerceIn(1, source.width - x)
        val h = ((bottom - top) * source.height).toInt().coerceIn(1, source.height - y)
        val slice = Bitmap.createBitmap(source, x, y, w, h)
        val scaled = if (scale == 1) slice else slice.scale(w * scale, h * scale)
        val image = if (invert) {
            val pixels = IntArray(scaled.width * scaled.height)
            scaled.getPixels(pixels, 0, scaled.width, 0, 0, scaled.width, scaled.height)
            for (i in pixels.indices) pixels[i] = pixels[i] xor 0x00ffffff
            Bitmap.createBitmap(pixels, scaled.width, scaled.height, Bitmap.Config.ARGB_8888)
        } else {
            scaled
        }
        try {
            api.setPageSegMode(mode)
            api.setImage(image)
            return api.getUTF8Text().orEmpty()
        } finally {
            api.clear()
            if (image !== scaled) image.recycle()
            if (scaled !== slice) scaled.recycle()
            if (slice !== source) slice.recycle()
        }
    }
}
