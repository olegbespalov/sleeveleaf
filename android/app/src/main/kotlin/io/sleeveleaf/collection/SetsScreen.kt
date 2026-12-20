package io.sleeveleaf.collection

import android.content.res.Resources
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.sleeveleaf.scanner.PageHeader
import io.sleeveleaf.scanner.R
import java.text.NumberFormat

@Composable
internal fun SetsScreen(model: CollectionPairingModel, snapshot: ConfirmedSnapshot, openSync: () -> Unit) {
    var album by rememberSaveable { mutableStateOf<String?>(null) }
    var search by rememberSaveable { mutableStateOf("") }
    var universe by rememberSaveable { mutableStateOf<String?>(null) }
    var order by rememberSaveable { mutableStateOf(SetOrder.NAME) }
    var worlds by remember { mutableStateOf(false) }
    var sorting by remember { mutableStateOf(false) }
    val scroll = rememberLazyListState()
    var lastQuery by rememberSaveable { mutableStateOf(listOf(search, universe, order.name)) }
    LaunchedEffect(search, universe, order) {
        val current = listOf(search, universe, order.name)
        if (lastQuery != current) scroll.scrollToItem(0)
        lastQuery = current
    }
    val code = album
    if (code != null) {
        BackHandler { album = null }
        GalleryScreen(model, snapshot, openSync, code) { album = null }
        return
    }
    PageHeader(stringResource(R.string.sets_tab))
    val result = model.repository.galleryOptions.collectionState()
    val options = result?.getOrNull()
    if (options == null) {
        if (result == null) {
            LinearProgressIndicator(Modifier.fillMaxWidth())
        } else {
            Text(stringResource(R.string.collection_data_error))
        }
        return
    }
    val sets = remember(options, search, universe, order) { options.albums.browse(search, universe, order) }
    val availableWorlds = remember(options) { options.albums.flatMap { it.universes }.toSortedSet() }
    Column {
        OutlinedTextField(
            search,
            { search = it },
            Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            label = { Text(stringResource(R.string.sets_search)) },
            singleLine = true
        )
        FlowRow(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            FilterChip(universe != null, { worlds = true }, {
                Text(universe?.let { Facet.UNIVERSE.display(it) } ?: stringResource(R.string.filter_any_universe))
            })
            OutlinedButton(onClick = { sorting = true }) { Text(stringResource(order.label())) }
        }
        LazyColumn(
            state = scroll,
            contentPadding = PaddingValues(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (sets.isEmpty()) {
                item {
                    Column {
                        Text(stringResource(R.string.sets_none))
                        if (universe != null || search.isNotEmpty()) {
                            TextButton(onClick = {
                                search = ""
                                universe = null
                            }) { Text(stringResource(R.string.reset_search)) }
                        }
                    }
                }
            }
            items(sets, key = { it.code }) { set ->
                ElevatedCard(onClick = { album = set.code }, modifier = Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(14.dp)) { AlbumTitle(set) }
                }
            }
        }
    }
    if (worlds) {
        ChoiceDialog(
            R.string.gallery_universe,
            listOf(null) + availableWorlds,
            universe,
            { it?.let { key -> Facet.UNIVERSE.display(key) } ?: stringResource(R.string.filter_any_universe) },
            { worlds = false }
        ) {
            universe = it
            worlds = false
        }
    }
    if (sorting) {
        ChoiceDialog(
            R.string.gallery_sort,
            SetOrder.entries,
            order,
            { stringResource(it.label()) },
            { sorting = false }
        ) {
            order = it
            sorting = false
        }
    }
}

internal fun Resources.albumPercent(owned: Int, total: Int): String {
    // Round half up in integer tenths of a percent, as on desktop.
    val tenths = (owned * 1000L + total / 2) / total
    if (owned > 0 && tenths == 0L) return getString(R.string.album_progress_tiny)
    if (owned < total && tenths == 1000L) return getString(R.string.album_progress_nearly_full)
    val percent = NumberFormat.getPercentInstance(configuration.locales[0]).apply { maximumFractionDigits = 1 }
    return percent.format(tenths / 1000.0)
}

@Composable
internal fun AlbumTitle(set: OwnedSet) {
    Text(set.name, style = MaterialTheme.typography.titleMedium)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(listOfNotNull(set.code.uppercase(), set.year).joinToString(" · "))
        val total = set.size
        if (total == null || total <= 0) {
            Text(stringResource(R.string.album_owned, set.owned))
        } else {
            val percent = LocalResources.current.albumPercent(set.owned, total)
            Text(stringResource(R.string.album_progress, set.owned, total, percent))
        }
    }
    EstimateLabel(set.estimate)
    set.completion?.let {
        LinearProgressIndicator(progress = { it.toFloat() }, modifier = Modifier.fillMaxWidth().padding(top = 8.dp))
    }
}
