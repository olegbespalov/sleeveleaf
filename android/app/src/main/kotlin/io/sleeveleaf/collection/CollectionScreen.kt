package io.sleeveleaf.collection

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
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
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.TextPicker
import io.sleeveleaf.scanner.finishLabel
import io.sleeveleaf.scanner.languageLabel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.map

private const val PAGE_SIZE = 50

@Composable
internal fun <T> Flow<T>.collectionState(): Result<T>? {
    val result = remember(this) { map { Result.success(it) }.catch { emit(Result.failure(it)) } }
    return result.collectAsStateWithLifecycle(initialValue = null).value
}

@Composable
internal fun CollectionScreen(model: CollectionPairingModel, openSync: () -> Unit) {
    val repository = model.repository
    val status = repository.confirmed.collectionState()
    val snapshot = status?.getOrNull()
    if (snapshot == null) {
        Column(Modifier.fillMaxSize().padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(
                stringResource(R.string.collection_tab),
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

    var search by rememberSaveable { mutableStateOf("") }
    var set by rememberSaveable { mutableStateOf<String?>(null) }
    var language by rememberSaveable { mutableStateOf<String?>(null) }
    var foilsOnly by rememberSaveable { mutableStateOf(false) }
    var selected by remember { mutableStateOf<Variant?>(null) }
    val query = GalleryQuery(search.trim(), set, language, foilsOnly)
    Column(Modifier.fillMaxSize().imePadding()) {
        if (selected == null) {
            EditToolbar(model, snapshot.source, openSync)
            val options = repository.galleryOptions.collectionState()?.getOrNull()
            GalleryControls(
                search,
                { search = it },
                query,
                options,
                onSet = { set = it },
                onLanguage = { language = it },
                toggleFoils = { foilsOnly = !foilsOnly }
            )
        }
        key(snapshot.source, snapshot.snapshotId, query) {
            Gallery(model, snapshot.source, query, selected) { selected = it }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun GalleryControls(
    search: String,
    onSearch: (String) -> Unit,
    query: GalleryQuery,
    options: GalleryOptions?,
    onSet: (String?) -> Unit,
    onLanguage: (String?) -> Unit,
    toggleFoils: () -> Unit
) {
    Column(Modifier.padding(horizontal = 16.dp, vertical = 6.dp)) {
        OutlinedTextField(
            search,
            onSearch,
            modifier = Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.collection_search)) },
            singleLine = true
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.padding(top = 8.dp)
        ) {
            val sets = listOf("" to stringResource(R.string.collection_all_sets)) +
                options?.sets.orEmpty().map { it to it.uppercase() }
            val languages = listOf("" to stringResource(R.string.collection_all_languages)) +
                options?.languages.orEmpty().map { it to languageLabel(it) }
            TextPicker(stringResource(R.string.collection_set), query.set.orEmpty(), sets) {
                onSet(it.ifEmpty { null })
            }
            TextPicker(stringResource(R.string.language), query.language.orEmpty(), languages) {
                onLanguage(it.ifEmpty { null })
            }
            FilterChip(
                selected = query.foilsOnly,
                onClick = toggleFoils,
                label = { Text(stringResource(R.string.collection_foils)) }
            )
        }
    }
}

@Composable
private fun Gallery(
    model: CollectionPairingModel,
    source: Source,
    query: GalleryQuery,
    selected: Variant?,
    select: (Variant?) -> Unit
) {
    val scroll = rememberLazyListState()
    var pages by rememberSaveable { mutableIntStateOf(1) }
    val repository = model.repository
    val result = remember(repository, query, pages) {
        repository.gallery(query, 0, pages * PAGE_SIZE + 1)
    }.collectionState()

    if (selected != null) {
        BackHandler { select(null) }
        VariantDetails(model, source, selected) { select(null) }
        return
    }

    val rows = result?.getOrNull()
    val visible = rows?.take(pages * PAGE_SIZE)
    val more = rows != null && rows.size > pages * PAGE_SIZE
    val emptyLabel = if (query == GalleryQuery()) R.string.collection_empty else R.string.collection_no_matches
    when {
        result?.isFailure == true -> Text(stringResource(R.string.collection_data_error), Modifier.padding(16.dp))
        visible == null -> LinearProgressIndicator(Modifier.fillMaxWidth())
        visible.isEmpty() -> Text(stringResource(emptyLabel), Modifier.padding(16.dp))
        else -> LazyColumn(
            state = scroll,
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            items(visible) { row ->
                ElevatedCard(onClick = { select(row.variant) }, modifier = Modifier.fillMaxWidth()) {
                    Row(
                        Modifier.padding(12.dp),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        val position = row.positions.first()
                        CardPreview(model.artwork, source, position)
                        Column {
                            Text(position.printedName ?: position.name, style = MaterialTheme.typography.titleMedium)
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

@Composable
private fun VariantDetails(model: CollectionPairingModel, source: Source, variant: Variant, back: () -> Unit) {
    val repository = model.repository
    val pending = repository.pending.collectionState()?.getOrNull().orEmpty()
    val result = remember(repository, variant) { repository.details(variant) }.collectionState()
    val row = result?.getOrNull()
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        TextButton(onClick = back) { Text(stringResource(R.string.collection_back)) }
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
