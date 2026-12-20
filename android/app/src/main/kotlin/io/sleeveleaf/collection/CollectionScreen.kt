package io.sleeveleaf.collection

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.imageResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.sleeveleaf.scanner.PageHeader
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.finishLabel
import io.sleeveleaf.scanner.languageLabel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.map
import kotlinx.serialization.json.Json

private const val PAGE_SIZE = 50

@Composable
internal fun <T> Flow<T>.collectionState(): Result<T>? {
    val result = remember(this) { map { Result.success(it) }.catch { emit(Result.failure(it)) } }
    return result.collectAsStateWithLifecycle(initialValue = null).value
}

@Composable
internal fun NoCollection(model: CollectionPairingModel, failed: Boolean, openSync: () -> Unit) {
    val state by model.screen.collectAsStateWithLifecycle()
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        Text(stringResource(if (failed) R.string.collection_data_error else R.string.collection_first_sync))
        if (state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        state.notice?.let { Text(stringResource(it)) }
        val download = state.paired && !failed
        Button(onClick = { if (download) model.sync() else openSync() }, enabled = !state.busy) {
            Text(
                stringResource(
                    when {
                        download -> R.string.download_collection
                        failed -> R.string.collection_open_sync
                        else -> R.string.connect_phone
                    }
                )
            )
        }
    }
}

private inline fun <reified T> jsonSaver() = Saver<T, String>(
    save = { Json.encodeToString(it) },
    restore = { Json.decodeFromString(it) }
)

private val variantSaver = jsonSaver<Variant?>()
private val trailSaver = jsonSaver<List<Variant>>()
private val querySaver = jsonSaver<GalleryQuery>()

@Composable
internal fun GalleryScreen(
    model: CollectionPairingModel,
    snapshot: ConfirmedSnapshot,
    openSync: () -> Unit,
    album: String? = null,
    deck: String? = null,
    deckTitle: String? = null,
    back: () -> Unit = {}
) {
    val source = snapshot.source
    val repository = model.repository
    val scroll = key(source, album, deck) { rememberLazyListState() }
    var query by rememberSaveable(album, deck, stateSaver = querySaver) {
        val order = if (album == null) CardOrder.RECENT else CardOrder.NUMBER
        mutableStateOf(GalleryQuery(album = album, deck = deck, order = order))
    }
    var selected by rememberSaveable(source, album, deck, stateSaver = variantSaver) { mutableStateOf<Variant?>(null) }
    var pages by rememberSaveable(query) { mutableIntStateOf(1) }
    val result = key(repository, query) {
        remember {
            repository.pagedGallery(query, snapshotFlow { pages * PAGE_SIZE + 1 })
        }.collectionState()
    }
    val summary = remember(repository, album, deck) {
        when {
            deck != null -> repository.deckOptions(deck)
            album != null -> repository.albumOptions(album)
            else -> repository.galleryOptions
        }
    }.collectionState()

    val current = selected
    if (current != null) {
        val window = result?.getOrNull().orEmpty()
        val index = window.indexOfFirst { it.variant == current }
        LaunchedEffect(index, window.size) {
            if (index >= pages * PAGE_SIZE - 1 && window.size > pages * PAGE_SIZE) pages++
        }
        val previous = window.getOrNull(index - 1)?.variant
        val next = if (index >= 0) window.getOrNull(index + 1)?.variant else null
        val label = when {
            album != null -> R.string.album_back
            deck != null -> R.string.back_library
            else -> R.string.collection_back
        }
        VariantDetails(
            model, source, current, label, deck, previous, next,
            step = { selected = it }, openSync = openSync, back = { selected = null }
        )
        return
    }

    val rows = result?.getOrNull()
    val visible = rows?.subList(0, minOf(rows.size, pages * PAGE_SIZE))
    val more = rows != null && rows.size > pages * PAGE_SIZE
    val options = summary?.getOrNull()
    val emptyLabel = when {
        options?.copies != 0L -> R.string.collection_no_matches
        deck != null -> R.string.deck_empty
        else -> R.string.collection_empty
    }
    val symbols = ImageBitmap.imageResource(R.drawable.card_symbols)
    val sheet = ImageBitmap.imageResource(R.drawable.gallery_badges)
    val dark = MaterialTheme.colorScheme.surface.luminance() < 0.5f
    val badges = remember(sheet, dark) { GalleryBadges(sheet, dark) }
    Column {
        when {
            deckTitle != null -> PageHeader(deckTitle, back)
            album != null -> PageHeader(stringResource(R.string.sets_tab), back, R.string.sets_back)
            else -> PageHeader(stringResource(R.string.collection_tab))
        }
        // Avoid clamping a restored scroll position to the header while the database is loading.
        val beyondHeader by remember(scroll) { derivedStateOf { scroll.firstVisibleItemIndex > 0 } }
        if (result == null && beyondHeader) {
            LinearProgressIndicator(Modifier.fillMaxWidth())
            return@Column
        }
        val collection = album == null && deck == null
        Box(Modifier.fillMaxSize().imePadding()) {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                state = scroll,
                contentPadding = PaddingValues(
                    start = 16.dp,
                    top = 16.dp,
                    end = 16.dp,
                    bottom = if (collection) 88.dp else 16.dp
                ),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                item {
                    Column {
                        if (album != null) {
                            options?.albums?.singleOrNull()?.let { AlbumTitle(it) }
                        } else if (deck == null) {
                            PendingEdits(model, openSync)
                        }
                        options?.let { GalleryControls(query, it, badges) { next -> query = next } }
                    }
                }
                if (result?.isFailure == true || summary?.isFailure == true) {
                    item { Text(stringResource(R.string.collection_data_error)) }
                }
                when {
                    visible == null || visible.isEmpty() && options == null -> {
                        if (result == null || summary == null) item { LinearProgressIndicator(Modifier.fillMaxWidth()) }
                    }
                    visible.isEmpty() -> item {
                        Column {
                            Text(stringResource(emptyLabel))
                            val reset = GalleryQuery(album = album, deck = deck, order = query.order)
                            if (query != reset) {
                                TextButton(onClick = { query = reset }) { Text(stringResource(R.string.reset_search)) }
                            }
                        }
                    }
                    else -> {
                        items(visible) { row ->
                            ElevatedCard(onClick = { selected = row.variant }, modifier = Modifier.fillMaxWidth()) {
                                GalleryEntry(row, badges, symbols, model.artwork, source)
                            }
                        }
                        if (more) {
                            item(key = "more") {
                                LinearProgressIndicator(Modifier.fillMaxWidth())
                                LaunchedEffect(visible.size) {
                                    if (pages * PAGE_SIZE == visible.size) pages++
                                }
                            }
                        }
                    }
                }
            }
            if (collection) {
                AddCardButton(model, source, Modifier.align(Alignment.BottomEnd).padding(16.dp))
            }
        }
    }
}

@Composable
private fun GalleryEntry(
    row: GalleryRow,
    badges: GalleryBadges,
    symbols: ImageBitmap,
    artwork: CollectionArtwork,
    source: Source
) {
    Row(
        Modifier.padding(12.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        val position = row.positions.first()
        GalleryPreview(row, badges) { CardPreview(artwork, source, position) }
        Column {
            GalleryTitle(position, symbols)
            printingLabel(position)?.let {
                Text(it, style = MaterialTheme.typography.bodySmall)
            }
            Text(languageLabel(row.variant.language), style = MaterialTheme.typography.bodySmall)
            UnitPrice(position.details?.quote)
            if (position.referenceArt) {
                Text(
                    stringResource(R.string.art_reference),
                    style = MaterialTheme.typography.labelSmall
                )
            }
        }
    }
}

@Composable
internal fun VariantDetails(
    model: CollectionPairingModel,
    source: Source,
    initial: Variant,
    label: Int = R.string.back_library,
    deck: String? = null,
    previous: Variant? = null,
    next: Variant? = null,
    step: (Variant) -> Unit = {},
    openSync: () -> Unit,
    back: () -> Unit
) {
    val repository = model.repository
    var trail by rememberSaveable(initial, stateSaver = trailSaver) { mutableStateOf(emptyList<Variant>()) }
    val variant = trail.lastOrNull() ?: initial
    val close = { if (trail.isEmpty()) back() else trail = trail.dropLast(1) }
    BackHandler { close() }
    val pending = repository.pending.collectionState()?.getOrNull().orEmpty()
    Column {
        PageHeader(stringResource(R.string.nav_card), close, if (trail.isEmpty()) label else R.string.back_library)
        key(variant) {
            val result = remember(repository, variant) { repository.details(variant) }.collectionState()
            val full = result?.getOrNull()
            val row = if (deck == null || trail.isNotEmpty()) {
                full
            } else {
                full?.let {
                    val members = it.positions.filter { p -> deck in p.details?.decks.orEmpty() }
                    if (members.isEmpty()) null else it.copy(positions = members)
                }
            }
            val swipe = if (trail.isEmpty()) {
                Modifier.pointerInput(previous, next) {
                    var distance = 0f
                    val threshold = 56.dp.toPx()
                    detectHorizontalDragGestures(
                        onDragStart = { distance = 0f },
                        onDragEnd = {
                            if (distance > threshold) previous?.let(step)
                            if (distance < -threshold) next?.let(step)
                        }
                    ) { _, delta -> distance += delta }
                }
            } else {
                Modifier
            }
            Column(
                Modifier.fillMaxSize().then(swipe).verticalScroll(rememberScrollState()).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    if (trail.isEmpty() && (previous != null || next != null)) {
                        TextButton(onClick = { previous?.let(step) }, enabled = previous != null) {
                            Text(stringResource(R.string.card_previous))
                        }
                        TextButton(onClick = { next?.let(step) }, enabled = next != null) {
                            Text(stringResource(R.string.card_next))
                        }
                    }
                }
                when {
                    result == null -> LinearProgressIndicator(Modifier.fillMaxWidth())
                    result.isFailure -> Text(stringResource(R.string.collection_data_error))
                    row == null -> Text(stringResource(R.string.collection_variant_missing))
                    else -> {
                        val first = row.positions.first()
                        val split = " // " in first.name
                        if (!split) {
                            Text(
                                first.printedName ?: first.name,
                                modifier = Modifier.semantics { heading() },
                                style = MaterialTheme.typography.headlineMedium
                            )
                            if (first.printedName != null && first.printedName != first.name) Text(first.name)
                        }
                        Text(variantLabel(row))
                        if (split) PrintedDetails(first)
                        for (position in row.positions) {
                            ElevatedCard(Modifier.fillMaxWidth()) {
                                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    if (split) {
                                        Row(
                                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                                            verticalAlignment = Alignment.CenterVertically
                                        ) {
                                            Box(Modifier.fillMaxWidth(0.4f)) {
                                                CardPreview(model.artwork, source, position, large = true)
                                            }
                                            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                                PrintingInfo(position)
                                            }
                                        }
                                    } else {
                                        CardPreview(model.artwork, source, position, large = true)
                                        PrintingInfo(position)
                                    }
                                    if (row.positions.size > 1) {
                                        Text(position.key.printingId, style = MaterialTheme.typography.bodySmall)
                                        Text(stringResource(R.string.collection_copies, position.quantity))
                                    }
                                    key(position.key) {
                                        val item = pending.firstOrNull { it.display().key == position.key }
                                        QuantityControls(model, source, position, item, openSync)
                                    }
                                }
                            }
                        }
                        if (!split && first.details != null) PrintedDetails(first)
                        ArtistCredits(first)
                        RelatedCards(repository, row) { trail = trail + it }
                    }
                }
            }
        }
    }
}

@Composable
private fun PrintingInfo(position: Position) {
    if (position.referenceArt) Text(stringResource(R.string.art_reference))
    printingLabel(position)?.let { Text(it) }
    position.releaseYear?.let {
        Text(stringResource(R.string.collection_year, it.toString()))
    }
    UnitPrice(position.details?.quote, showSource = true)
    position.location?.let { Text(stringResource(R.string.collection_location, it)) }
}

@Composable
internal fun printingLabel(position: Position): String? {
    val set = position.setName ?: position.set?.uppercase()
    val number = position.collectorNumber ?: return set
    return if (set != null) {
        stringResource(R.string.collector_name, number, set)
    } else {
        stringResource(R.string.collection_number, number)
    }
}

@Composable
internal fun variantLabel(row: GalleryRow): String = stringResource(
    R.string.collection_variant,
    languageLabel(row.variant.language),
    finishLabel(row.variant.finish.name.lowercase()),
    row.positions.sumOf { it.quantity.toLong() }
)
