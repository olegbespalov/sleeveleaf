package io.sleeveleaf.collection

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.sleeveleaf.scanner.R

@Composable
internal fun GalleryControls(
    query: GalleryQuery,
    options: GalleryOptions,
    badges: GalleryBadges,
    update: (GalleryQuery) -> Unit
) {
    var summary by remember { mutableStateOf(false) }
    var filters by remember { mutableStateOf(false) }
    var properties by remember { mutableStateOf(false) }
    var sorting by remember { mutableStateOf(false) }
    val facets = Facet.entries.filterNot { query.album != null && it == Facet.SET }
    val active = facets.filter { query.selected(it) != null }
    Column(Modifier.fillMaxWidth()) {
        FlowRow(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            itemVerticalAlignment = Alignment.CenterVertically
        ) {
            Text(stringResource(R.string.gallery_unique, options.unique), style = MaterialTheme.typography.labelLarge)
            Text(
                stringResource(R.string.collection_copies, options.copies),
                style = MaterialTheme.typography.labelLarge
            )
            FilterChip(
                selected = query.foilsOnly,
                onClick = { update(query.copy(foilsOnly = !query.foilsOnly)) },
                label = { Text(stringResource(R.string.gallery_foils, options.foils)) },
                leadingIcon = { badges.Icon("foil") }
            )
        }
        if (query.album == null) EstimateLabel(options.estimate)
        OutlinedTextField(
            query.search,
            { update(query.copy(search = it)) },
            modifier = Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.collection_search)) },
            singleLine = true
        )
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TextButton(onClick = { summary = true }) { Text(stringResource(R.string.gallery_summary)) }
            OutlinedButton(onClick = { filters = true }) { Text(stringResource(R.string.gallery_filters)) }
            SortButton(query.order.label()) { sorting = true }
        }
        if (active.isNotEmpty() || query.properties.active) {
            FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (query.properties.active) {
                    FilterChip(true, { properties = true }, { Text(stringResource(R.string.card_properties)) })
                }
                for (facet in active) {
                    FilterChip(true, { update(query.select(facet, null, options)) }, {
                        Text(facet.display(checkNotNull(query.selected(facet))))
                    })
                }
            }
        }
    }
    if (sorting) {
        ChoiceDialog(
            R.string.gallery_sort,
            CardOrder.entries,
            query.order,
            { stringResource(it.label()) },
            { sorting = false }
        ) {
            update(query.copy(order = it))
            sorting = false
        }
    }
    if (summary) {
        Panel(R.string.gallery_summary, { summary = false }) {
            FilterChip(query.foilsOnly, {
                update(query.copy(foilsOnly = !query.foilsOnly))
                summary = false
            }, {
                Text(stringResource(R.string.gallery_count, stringResource(R.string.collection_foils), options.foils))
            }, leadingIcon = { badges.Icon("foil") })
            for (facet in summaryFacets) {
                Text(stringResource(facet.label()), style = MaterialTheme.typography.titleSmall)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for ((key, count) in options.counts[facet].orEmpty().toSortedMap()) {
                        val selected = query.selected(facet) == key
                        FilterChip(selected, {
                            update(query.select(facet, if (selected) null else key, options))
                            summary = false
                        }, {
                            Text(stringResource(R.string.gallery_count, facet.display(key), count))
                        }, leadingIcon = badges.leadingIcon(facet, key))
                    }
                }
            }
        }
    }
    if (properties) {
        PropertyDialog(query.properties, options.propertiesFor(query.selected(Facet.TYPE)), { properties = false }) {
            update(query.copy(properties = it))
            filters = false
            properties = false
        }
    }
    if (filters && !properties) {
        var editing by remember { mutableStateOf<Facet?>(null) }
        val facet = editing
        if (facet == null) {
            Panel(R.string.gallery_filters, { filters = false }) {
                TextButton(onClick = {
                    properties = true
                }) { Text(stringResource(R.string.card_properties)) }
                for (item in facets) {
                    val value = query.selected(item)
                    TextButton(onClick = { editing = item }, modifier = Modifier.fillMaxWidth()) {
                        Text(stringResource(item.label()), Modifier.weight(1f))
                        Text(
                            value?.let {
                                item.display(it)
                            } ?: stringResource(R.string.gallery_all),
                            Modifier.weight(1f)
                        )
                    }
                }
                TextButton(onClick = {
                    update(
                        GalleryQuery(search = query.search, order = query.order, album = query.album, deck = query.deck)
                    )
                    filters = false
                }) { Text(stringResource(R.string.filter_clear)) }
            }
        } else {
            val choices = if (facet == Facet.SET) {
                options.compatibleSets(query.selected(Facet.UNIVERSE))
            } else {
                options.choices[facet].orEmpty().toList()
            }
            val all = when (facet) {
                Facet.SET -> R.string.collection_all_sets
                Facet.LANGUAGE -> R.string.collection_all_languages
                else -> R.string.gallery_all
            }
            ChoiceDialog(
                facet.label(),
                listOf(null) + choices,
                query.selected(facet),
                { key -> key?.let { facet.display(it) } ?: stringResource(all) },
                { editing = null },
                icon = { badges.leadingIcon(facet, it) }
            ) {
                update(query.select(facet, it, options))
                editing = null
            }
        }
    }
}

@Composable
internal fun SortButton(order: Int, onClick: () -> Unit) {
    TextButton(onClick = onClick) {
        Icon(painterResource(R.drawable.gallery_sort), stringResource(R.string.gallery_sort))
        Text(stringResource(order), Modifier.padding(start = 6.dp))
    }
}

@Composable
private fun Panel(title: Int, close: () -> Unit, content: @Composable () -> Unit) {
    AlertDialog(
        onDismissRequest = close,
        title = { Text(stringResource(title)) },
        text = { Column(Modifier.verticalScroll(rememberScrollState())) { content() } },
        confirmButton = { TextButton(onClick = close) { Text(stringResource(R.string.gallery_done)) } }
    )
}

@Composable
internal fun <T> ChoiceDialog(
    title: Int,
    choices: List<T>,
    selected: T,
    label: @Composable (T) -> String,
    close: () -> Unit,
    searchable: Boolean = choices.size > 10,
    icon: (T) -> (@Composable () -> Unit)? = { null },
    select: (T) -> Unit
) {
    var search by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = close,
        title = { Text(stringResource(title)) },
        text = {
            Column {
                if (searchable) {
                    OutlinedTextField(
                        search,
                        { search = it },
                        singleLine = true,
                        label = { Text(stringResource(R.string.gallery_find)) }
                    )
                }
                val matching = choices.filter { search.isBlank() || label(it).contains(search.trim(), true) }
                LazyColumn(Modifier.heightIn(max = 400.dp)) {
                    items(matching) { item ->
                        FilterChip(
                            item == selected,
                            { select(item) },
                            { Text(label(item), Modifier.padding(4.dp)) },
                            modifier = Modifier.fillMaxWidth(),
                            leadingIcon = icon(item)
                        )
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = close) { Text(stringResource(R.string.cancel)) } }
    )
}
