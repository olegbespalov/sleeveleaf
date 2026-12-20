package io.sleeveleaf.collection

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.imageResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import io.sleeveleaf.scanner.PageHeader
import io.sleeveleaf.scanner.R
import java.math.BigInteger
import java.text.NumberFormat

@Composable
private fun Quote.amount(value: BigInteger): String {
    val format = NumberFormat.getNumberInstance(LocalResources.current.configuration.locales[0])
    format.minimumFractionDigits = 2
    format.maximumFractionDigits = 2
    val symbol = when (currency) {
        "EUR" -> "€"
        "USD" -> "$"
        else -> currency
    }
    return stringResource(R.string.price_amount, symbol, format.format(value.toBigDecimal(2)))
}

@Composable
private fun Quote.source() = stringResource(
    R.string.price_source,
    if (market == "cardmarket") "Cardmarket Trend" else "Scryfall",
    date
)

@Composable
internal fun UnitPrice(quote: Quote?, showSource: Boolean = false) {
    if (quote == null) return
    val amount = quote.amount(quote.cents.toBigInteger())
    if (showSource) {
        Text(stringResource(R.string.price_unit, amount))
        Text(quote.source(), style = MaterialTheme.typography.bodySmall)
    } else {
        Text(amount, style = MaterialTheme.typography.labelMedium)
    }
}

@Composable
internal fun EstimateLabel(estimate: Estimate?) {
    if (estimate == null) return
    Text(
        stringResource(R.string.price_estimate, estimate.quote.amount(estimate.cents)),
        style = MaterialTheme.typography.titleSmall
    )
    if (estimate.priced < estimate.total) {
        Text(stringResource(R.string.price_coverage, estimate.priced, estimate.total))
    }
    Text(estimate.quote.source(), style = MaterialTheme.typography.bodySmall)
}

@Composable
internal fun GalleryTitle(position: Position, symbols: ImageBitmap) {
    if (" // " !in position.name) {
        Text(position.printedName ?: position.name, style = MaterialTheme.typography.titleMedium)
        return
    }
    val sections = (position.details ?: CardDetails()).sections(position.name, position.printedName).first
    UnmatchedTitle(position, sections)
    for (section in sections) FaceHeading(section, symbols, compact = true)
}

@Composable
private fun UnmatchedTitle(position: Position, sections: List<FaceSection>) {
    if (position.printedName != null && sections.first().printedName == null) {
        Text(position.printedName, style = MaterialTheme.typography.titleMedium)
    }
}

@Composable
private fun FaceHeading(section: FaceSection, symbols: ImageBitmap, compact: Boolean) {
    val style = if (compact) MaterialTheme.typography.titleMedium else MaterialTheme.typography.titleLarge
    FlowRow(
        Modifier.fillMaxWidth().semantics(mergeDescendants = true) { if (!compact) heading() },
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Text(
            section.printedName ?: section.name,
            Modifier.align(Alignment.CenterVertically).padding(end = 8.dp),
            style = style
        )
        section.cost?.let { cost ->
            Column(Modifier.align(Alignment.CenterVertically)) {
                CardText(cost, symbols, style = MaterialTheme.typography.titleMedium)
            }
        }
    }
}

@Composable
private fun FaceBody(section: FaceSection, symbols: ImageBitmap) {
    section.face?.let {
        it.line?.let { line -> Text(line, style = MaterialTheme.typography.labelLarge) }
        if (it.power != null && it.toughness != null) Text("${it.power} / ${it.toughness}")
    }
    for (rule in section.rules) CardText(rule.text, symbols)
}

@Composable
internal fun PrintedDetails(position: Position) {
    val details = position.details ?: CardDetails()
    val (sections, shared) = details.sections(position.name, position.printedName)
    val symbols = ImageBitmap.imageResource(R.drawable.card_symbols)
    if (sections.size > 1) {
        UnmatchedTitle(position, sections)
        for (section in sections) {
            Surface(
                shape = MaterialTheme.shapes.medium,
                color = MaterialTheme.colorScheme.primary.copy(alpha = 0.09f),
                contentColor = MaterialTheme.colorScheme.onSurface
            ) {
                Column(Modifier.fillMaxWidth().padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    FaceHeading(section, symbols, compact = false)
                    if (section.printedName != null && section.printedName != section.name) {
                        Text(section.name, style = MaterialTheme.typography.bodySmall)
                    }
                    FaceBody(section, symbols)
                }
            }
        }
    } else {
        val section = sections.single()
        section.cost?.let {
            CardText(it, symbols, prefix = "${section.name}   ", style = MaterialTheme.typography.titleMedium)
        }
        FaceBody(section, symbols)
    }
    if (shared.isNotEmpty()) {
        Text(stringResource(R.string.card_rules), style = MaterialTheme.typography.titleMedium)
        for (rule in shared) {
            rule.heading?.let { Text(it, style = MaterialTheme.typography.labelMedium) }
            CardText(rule.text, symbols)
        }
    }
}

@Composable
internal fun ArtistCredits(position: Position) {
    val details = position.details
    val credits = details?.artists.orEmpty().map { listOfNotNull(it.face, it.name).joinToString(" · ") }
        .ifEmpty { position.gallery?.artists.orEmpty() }
    for (credit in credits) {
        Text(stringResource(R.string.card_credits, credit), style = MaterialTheme.typography.bodySmall)
    }
}

@Composable
internal fun RelatedCards(repository: CollectionRepository, row: GalleryRow, open: (Variant) -> Unit) {
    val reprints = row.positions.flatMap { it.details?.reprints.orEmpty() }.distinct()
    val linked = row.positions.flatMap { it.details?.linked.orEmpty() }.distinct() - reprints.toSet()
    val groups = listOf(row.variant.groupId) + reprints + linked
    val matches = remember(repository, groups) { repository.related(groups) }.collectionState()
    val byGroup = matches?.getOrNull().orEmpty().filter { it.variant != row.variant }.groupBy { it.variant.groupId }
    for ((title, ids) in listOf(
        R.string.card_variants to listOf(row.variant.groupId),
        R.string.card_reprints to reprints,
        R.string.card_linked to linked
    )) {
        val rows = ids.flatMap { byGroup[it].orEmpty() }
        if (rows.isEmpty()) continue
        Text(stringResource(title), style = MaterialTheme.typography.titleMedium)
        for (other in rows) {
            val p = other.positions.first()
            TextButton(onClick = { open(other.variant) }, modifier = Modifier.fillMaxWidth()) {
                Column(Modifier.fillMaxWidth()) {
                    Text(p.printedName ?: p.name)
                    Text(listOfNotNull(printingLabel(p), p.releaseYear).joinToString(" · "))
                    Text(variantLabel(other))
                }
            }
        }
    }
}

@Composable
internal fun DecksScreen(
    model: CollectionPairingModel,
    snapshot: ConfirmedSnapshot,
    openSync: () -> Unit,
    initial: String? = null,
    back: (() -> Unit)? = null
) {
    val scroll = rememberLazyListState()
    val result = model.repository.decks.collectionState()
    val decks = result?.getOrNull()
    var selected by rememberSaveable(initial) { mutableStateOf(initial) }
    val id = selected
    val close = back ?: { selected = null }
    if (id != null && decks?.containsKey(id) == true) {
        BackHandler(onBack = close)
        GalleryScreen(model, snapshot, openSync, deck = id, deckTitle = decks.getValue(id), back = close)
        return
    }
    PageHeader(stringResource(R.string.decks_tab), back)
    if (result == null) {
        LinearProgressIndicator()
        return
    }
    LazyColumn(
        Modifier.fillMaxSize(),
        state = scroll,
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        when {
            decks == null -> item { Text(stringResource(R.string.collection_data_error)) }
            decks.isEmpty() -> item { Text(stringResource(R.string.empty_decks)) }
            else -> items(decks.keys.toList(), key = { it }) { deck ->
                ElevatedCard(onClick = { selected = deck }, modifier = Modifier.fillMaxWidth()) {
                    Text(decks.getValue(deck), Modifier.padding(16.dp), style = MaterialTheme.typography.titleMedium)
                }
            }
        }
    }
}

@Composable
internal fun ActivityScreen(repository: CollectionRepository) {
    var limit by rememberSaveable { mutableIntStateOf(30) }
    val result = remember(repository, limit) { repository.activity(limit + 1) }.collectionState()
    val records = result?.getOrNull()
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        when {
            result == null -> item { LinearProgressIndicator() }
            records == null -> item { Text(stringResource(R.string.collection_data_error)) }
            records.isEmpty() -> item { Text(stringResource(R.string.empty_activity)) }
            else -> {
                items(records.take(limit), key = { it.id }) { batch ->
                    ElevatedCard(Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text(
                                stringResource(R.string.activity_batch, batch.id, batch.time),
                                style = MaterialTheme.typography.titleMedium
                            )
                            if (batch.undone) {
                                Text(stringResource(R.string.activity_undone), color = MaterialTheme.colorScheme.error)
                            }
                            Text(stringResource(R.string.activity_positions, batch.positions))
                            Text(stringResource(R.string.collection_copies, batch.counts.copies))
                            Text(stringResource(R.string.gallery_foils, batch.counts.foils))
                            for ((facet, entries) in batch.counts.breakdown()) {
                                Text(stringResource(facet.label()), style = MaterialTheme.typography.labelLarge)
                                val labels = entries.map { (name, count) ->
                                    stringResource(R.string.gallery_count, facet.display(name), count)
                                }
                                Text(labels.joinToString("    "))
                            }
                        }
                    }
                }
                if (records.size > limit) {
                    item { LaunchedEffect(records.size) { limit += 30 } }
                }
            }
        }
    }
}
