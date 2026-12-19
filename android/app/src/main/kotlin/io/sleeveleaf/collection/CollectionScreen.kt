package io.sleeveleaf.collection

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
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
internal fun CollectionScreen(model: CollectionPairingModel, sets: Boolean = false, openSync: () -> Unit) {
    val repository = model.repository
    val status = repository.confirmed.collectionState()
    val snapshot = status?.getOrNull()
    if (snapshot == null) {
        Column(Modifier.fillMaxSize().padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                stringResource(if (sets) R.string.sets_tab else R.string.collection_tab),
                modifier = Modifier.semantics { heading() },
                style = MaterialTheme.typography.headlineMedium
            )
            when {
                status == null -> LinearProgressIndicator(Modifier.fillMaxWidth())
                status.isFailure -> Text(stringResource(R.string.collection_data_error))
                else -> {
                    Text(stringResource(R.string.collection_first_sync))
                    Button(onClick = openSync) { Text(stringResource(R.string.collection_open_sync)) }
                }
            }
        }
        return
    }

    if (sets) SetsScreen(model, snapshot, openSync) else GalleryScreen(model, snapshot, openSync)
}

private val querySaver = Saver<GalleryQuery, String>(
    save = { Json.encodeToString(it) },
    restore = { Json.decodeFromString(it) }
)

@Composable
internal fun GalleryScreen(
    model: CollectionPairingModel,
    snapshot: ConfirmedSnapshot,
    openSync: () -> Unit,
    album: String? = null,
    back: () -> Unit = {}
) {
    val source = snapshot.source
    val repository = model.repository
    val scroll = rememberLazyListState()
    var query by rememberSaveable(album, stateSaver = querySaver) {
        mutableStateOf(if (album == null) GalleryQuery() else GalleryQuery(album = album, order = CardOrder.NUMBER))
    }
    var selected by remember { mutableStateOf<Variant?>(null) }
    var pages by rememberSaveable(query) { mutableIntStateOf(1) }
    val summary = remember(repository, album) {
        if (album == null) repository.galleryOptions else repository.albumOptions(album)
    }.collectionState()
    val result = key(repository, query) {
        remember {
            repository.pagedGallery(query, snapshotFlow { pages * PAGE_SIZE + 1 })
        }.collectionState()
    }

    if (selected != null) {
        BackHandler { selected = null }
        VariantDetails(model, source, checkNotNull(selected), album != null) { selected = null }
        return
    }

    val rows = result?.getOrNull()
    val visible = rows?.subList(0, minOf(rows.size, pages * PAGE_SIZE))
    val more = rows != null && rows.size > pages * PAGE_SIZE
    val options = summary?.getOrNull()
    val emptyLabel = if (options?.copies == 0L) R.string.collection_empty else R.string.collection_no_matches
    LazyColumn(
        modifier = Modifier.fillMaxSize().imePadding(),
        state = scroll,
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        item {
            Column {
                if (album != null) {
                    TextButton(onClick = back) { Text(stringResource(R.string.sets_back)) }
                    options?.albums?.singleOrNull()?.let { AlbumTitle(it) }
                } else {
                    EditToolbar(model, source, openSync)
                }
                options?.let { GalleryControls(query, it) { next -> query = next } }
            }
        }
        when {
            result?.isFailure == true || summary?.isFailure == true ->
                item { Text(stringResource(R.string.collection_data_error)) }
            visible == null || options == null -> item { LinearProgressIndicator(Modifier.fillMaxWidth()) }
            visible.isEmpty() -> item { Text(stringResource(emptyLabel)) }
            else -> {
                items(visible) { row ->
                    ElevatedCard(onClick = { selected = row.variant }, modifier = Modifier.fillMaxWidth()) {
                        Row(
                            Modifier.padding(12.dp),
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            val position = row.positions.first()
                            CardPreview(model.artwork, source, position)
                            Column {
                                Text(
                                    position.printedName ?: position.name,
                                    style = MaterialTheme.typography.titleMedium
                                )
                                printingLabel(position)?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
                                Text(variantLabel(row))
                                if (position.referenceArt) {
                                    Text(
                                        stringResource(R.string.art_reference),
                                        style = MaterialTheme.typography.labelSmall
                                    )
                                }
                            }
                        }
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
}

@Composable
private fun VariantDetails(
    model: CollectionPairingModel,
    source: Source,
    variant: Variant,
    inAlbum: Boolean,
    back: () -> Unit
) {
    val repository = model.repository
    val pending = repository.pending.collectionState()?.getOrNull().orEmpty()
    val result = remember(repository, variant) { repository.details(variant) }.collectionState()
    val row = result?.getOrNull()
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        TextButton(onClick = back) {
            Text(stringResource(if (inAlbum) R.string.album_back else R.string.collection_back))
        }
        when {
            result == null -> LinearProgressIndicator(Modifier.fillMaxWidth())
            result.isFailure -> Text(stringResource(R.string.collection_data_error))
            row == null -> Text(stringResource(R.string.collection_variant_missing))
            else -> {
                val first = row.positions.first()
                Text(
                    first.printedName ?: first.name,
                    modifier = Modifier.semantics { heading() },
                    style = MaterialTheme.typography.headlineMedium
                )
                if (first.printedName != null && first.printedName != first.name) Text(first.name)
                Text(variantLabel(row))
                for (position in row.positions) {
                    ElevatedCard(Modifier.fillMaxWidth()) {
                        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            CardPreview(model.artwork, source, position, large = true)
                            if (position.referenceArt) Text(stringResource(R.string.art_reference))
                            printingLabel(position)?.let { Text(it) }
                            position.releaseYear?.let { Text(stringResource(R.string.collection_year, it.toString())) }
                            position.location?.let { Text(stringResource(R.string.collection_location, it)) }
                            if (row.positions.size > 1) {
                                Text(position.key.printingId, style = MaterialTheme.typography.bodySmall)
                                Text(stringResource(R.string.collection_copies, position.quantity))
                            }
                            key(position.key) {
                                val item = pending.firstOrNull { it.display().key == position.key }
                                QuantityControls(model, source, position, item)
                            }
                        }
                    }
                }
            }
        }
    }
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
private fun variantLabel(row: GalleryRow): String = stringResource(
    R.string.collection_variant,
    languageLabel(row.variant.language),
    finishLabel(row.variant.finish.name.lowercase()),
    row.positions.sumOf { it.quantity.toLong() }
)
