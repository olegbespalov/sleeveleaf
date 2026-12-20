package io.sleeveleaf.collection

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.InlineTextContent
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.painter.BitmapPainter
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.Placeholder
import androidx.compose.ui.text.PlaceholderVerticalAlign
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em

// Each row matches eight 48px tiles rendered by draw_oracle_symbol in src/summary_icons.rs.
private val tiles = """
    W U B R G C S H
    T Q E P PW CHAOS A TK
    L D HW HR W/P U/P B/P R/P
    G/P C/P 2/W 2/U 2/B 2/R 2/G C/W
    C/U C/B C/R C/G W/U W/B W/R W/G
    U/W U/B U/R U/G B/W B/U B/R B/G
    R/W R/U R/B R/G G/W G/U G/B G/R
    W/U/P W/B/P W/R/P W/G/P U/W/P U/B/P U/R/P U/G/P
    B/W/P B/U/P B/R/P B/G/P R/W/P R/U/P R/B/P R/G/P
    G/W/P G/U/P G/B/P G/R/P
""".trim().split(Regex("\\s+")).withIndex().associate {
    it.value to it.index
}

private val genericCost = Regex("[0-9]{1,7}|[XYZ½∞]")

// Only replace complete, top-level symbols. Preserve unfamiliar and malformed notation verbatim.
internal fun cardSymbols(source: String): List<IntRange> = buildList {
    var depth = 0
    var start = 0
    for ((index, char) in source.withIndex()) {
        if (char == '{') {
            if (depth == 0) start = index
            depth++
        } else if (char == '}' && depth > 0) {
            depth--
            if (depth == 0) {
                val code = source.substring(start + 1, index)
                if (code in tiles || genericCost.matches(code)) add(start..index)
            }
        }
    }
}

@Composable
internal fun CardText(
    source: String,
    sheet: ImageBitmap,
    prefix: String = "",
    style: TextStyle = LocalTextStyle.current
) {
    val (text, symbols) = remember(source, sheet, prefix, style) {
        val content = mutableMapOf<String, InlineTextContent>()
        val annotated = buildAnnotatedString {
            append(prefix)
            var cursor = 0
            for (range in cardSymbols(source)) {
                append(source.substring(cursor, range.first))
                val code = source.substring(range.first + 1, range.last)
                content.getOrPut(code) { inlineSymbol(code, sheet, style) }
                appendInlineContent(code, source.substring(range))
                cursor = range.last + 1
            }
            append(source.substring(cursor))
        }
        annotated to content
    }
    Text(text, inlineContent = symbols, style = style)
}

private fun inlineSymbol(code: String, sheet: ImageBitmap, style: TextStyle): InlineTextContent {
    val tile = tiles[code]
    val width = if (tile == null && code.length > 2) 0.54f * code.length + 0.3f else 1.1f
    val space = Placeholder(width.em, 1.1.em, PlaceholderVerticalAlign.TextCenter)
    if (tile != null) {
        val side = sheet.width / 8
        val origin = IntOffset(tile % 8 * side, tile / 8 * side)
        val icon = BitmapPainter(sheet, origin, IntSize(side, side))
        return InlineTextContent(space) { Image(icon, contentDescription = null, modifier = Modifier.fillMaxSize()) }
    }
    return InlineTextContent(space) {
        Box(
            Modifier.fillMaxSize().padding(0.5.dp).background(Color(0xFFD2D6DA), CircleShape),
            contentAlignment = Alignment.Center
        ) {
            Text(
                code,
                modifier = Modifier.clearAndSetSemantics {},
                color = Color(0xFF2D3138),
                style = style.copy(
                    fontSize = style.fontSize * if (code.length == 1) 0.82f else 0.69f,
                    lineHeight = style.fontSize,
                    fontWeight = FontWeight.Bold
                ),
                maxLines = 1
            )
        }
    }
}
