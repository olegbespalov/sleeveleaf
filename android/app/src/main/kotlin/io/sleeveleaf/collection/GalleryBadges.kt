package io.sleeveleaf.collection

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.painter.BitmapPainter
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.finishLabel

// Desktop raster() in src/summary_icons.rs, four rows per theme (light first).
private val tiles = """
    artifact battle conspiracy creature dungeon enchantment spells kindred
    land phenomenon plane planeswalker scheme vanguard foil etched
    common uncommon rare mythic special bonus token unknown
    white blue black red green colorless multicolor any
""".trim().split(Regex("\\s+")).withIndex().associate {
    it.value to it.index
}

// Share the decoded sheet across the visible rows, summary and filters.
internal class GalleryBadges(private val sheet: ImageBitmap, private val dark: Boolean) {
    @Composable
    fun Icon(key: String, modifier: Modifier = Modifier, description: String? = null) {
        val painter = remember(this, key) {
            val name = if (key == "instant" || key == "sorcery") "spells" else key
            val tile = tiles[name] ?: tiles.getValue("unknown")
            val side = sheet.width / 8
            val y = tile / 8 * side + if (dark) sheet.height / 2 else 0
            BitmapPainter(sheet, IntOffset(tile % 8 * side, y), IntSize(side, side))
        }
        Image(painter, description, modifier.size(18.dp))
    }

    fun leadingIcon(facet: Facet, key: String?): (@Composable () -> Unit)? {
        if (facet != Facet.TYPE && facet != Facet.RARITY && facet != Facet.COLOR) return null
        return { Icon(key ?: "any") }
    }
}

private val tab = RoundedCornerShape(5.dp)
private val foilEdge = Brush.linearGradient(
    listOf(Color(0xFF427ECC), Color(0xFF33B78F), Color(0xFFF9C24B), Color(0xFFDB569B), Color(0xFF8261E2))
)

@Composable
internal fun GalleryPreview(row: GalleryRow, badges: GalleryBadges, preview: @Composable () -> Unit) {
    val finish = row.variant.finish
    val finishName = finishLabel(finish.name.lowercase())
    val frame = if (finish == Finish.FOIL) Modifier.border(2.dp, foilEdge, RoundedCornerShape(7.dp)) else Modifier
    Row(horizontalArrangement = Arrangement.spacedBy(3.dp)) {
        Box(frame.padding(2.dp).semantics { contentDescription = finishName }) { preview() }
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(2.dp)) {
            val count = row.positions.sumOf { it.quantity.toLong() }
            val description = stringResource(R.string.collection_copies, count)
            Box(
                Modifier.sizeIn(minWidth = 28.dp, minHeight = 24.dp)
                    .background(MaterialTheme.colorScheme.surface, tab)
                    .border(1.dp, MaterialTheme.colorScheme.primary, tab)
                    .padding(horizontal = 4.dp)
                    .clearAndSetSemantics { contentDescription = description },
                contentAlignment = Alignment.Center
            ) {
                Text(count.toString(), style = MaterialTheme.typography.titleSmall)
            }
            val field = row.positions.first().gallery
            val rarity = if (field?.token == true) "token" else field?.rarity
            val badge = Modifier.background(MaterialTheme.colorScheme.surfaceVariant, tab).padding(horizontal = 3.dp)
            if (rarity != null) badges.Icon(rarity, badge, Facet.RARITY.display(rarity))
            for (type in field?.types.orEmpty()) badges.Icon(type, badge, Facet.TYPE.display(type))
            if (finish == Finish.ETCHED) badges.Icon("etched", modifier = badge)
        }
    }
}
