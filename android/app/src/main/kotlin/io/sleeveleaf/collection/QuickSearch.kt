package io.sleeveleaf.collection

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.finishLabel
import io.sleeveleaf.scanner.languageLabel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

@Composable
internal fun QuickSearch(
    model: CollectionPairingModel,
    snapshot: ConfirmedSnapshot,
    sections: Map<Int, String>,
    close: () -> Unit,
    select: (Destination) -> Unit
) {
    val repository = model.repository
    val cards = repository.navigation.collectionState()
    val albums = repository.galleryOptions.collectionState()
    val decks = repository.decks.collectionState()
    var query by remember { mutableStateOf("") }
    var expanded by remember(query) { mutableStateOf(false) }
    val results by key(query) {
        produceState<List<Hit>?>(null, cards, albums, decks, sections, expanded) {
            if (query.isNotBlank() && !expanded) delay(100)
            value = withContext(Dispatchers.Default) {
                navigate(
                    query,
                    cards?.getOrNull().orEmpty(),
                    albums?.getOrNull()?.albums.orEmpty(),
                    decks?.getOrNull().orEmpty(),
                    sections,
                    limit = if (expanded) Int.MAX_VALUE else QUICK_PAGE + 1
                ) { ensureActive() }
            }
        }
    }
    val matches = results.orEmpty()
    Dialog(onDismissRequest = close) {
        Surface(shape = MaterialTheme.shapes.large) {
            Column(Modifier.padding(12.dp).imePadding()) {
                OutlinedTextField(
                    query,
                    { query = it },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.quick_hint)) }
                )
                when {
                    cards?.isFailure == true -> Text(stringResource(R.string.collection_data_error))
                    cards == null || results == null -> LinearProgressIndicator()
                    matches.isEmpty() -> Text(stringResource(R.string.quick_empty), Modifier.padding(12.dp))
                }
                LazyColumn(Modifier.weight(1f, fill = false)) {
                    items(if (expanded) matches else matches.take(QUICK_PAGE)) { hit ->
                        TextButton(onClick = { select(hit.destination) }, modifier = Modifier.fillMaxWidth()) {
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                val card = hit.card
                                if (card != null) {
                                    CachedPreview(
                                        model.artwork,
                                        snapshot.source,
                                        card.printing,
                                        card.number,
                                        card.reference
                                    )
                                }
                                Column {
                                    Text(hit.title)
                                    when (val target = hit.destination) {
                                        is Destination.Album -> Text(
                                            stringResource(R.string.sets_tab) + " · " + target.code.uppercase()
                                        )
                                        is Destination.Deck -> Text(stringResource(R.string.decks_tab))
                                        is Destination.Section -> Unit
                                        is Destination.Card -> {
                                            val v = target.variant
                                            Text(
                                                listOfNotNull(
                                                    card?.set?.uppercase(),
                                                    card?.number,
                                                    languageLabel(v.language),
                                                    finishLabel(v.finish.name.lowercase())
                                                ).joinToString(" · ")
                                            )
                                            if (card?.reference == true) Text(stringResource(R.string.art_reference))
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if (!expanded && matches.size > QUICK_PAGE) {
                        item {
                            TextButton(onClick = { expanded = true }) { Text(stringResource(R.string.quick_more)) }
                        }
                    }
                }
                TextButton(onClick = close) { Text(stringResource(R.string.cancel)) }
            }
        }
    }
}

@Composable
internal fun LibraryNavigation(
    model: CollectionPairingModel,
    sections: Map<Int, String>,
    section: (Int) -> Unit,
    content: @Composable () -> Unit
) {
    val snapshot = model.repository.confirmed.collectionState()?.getOrNull()
    var search by remember(snapshot?.source) { mutableStateOf(false) }
    var destination by remember(snapshot?.source) { mutableStateOf<Destination?>(null) }
    val close = { destination = null }
    BackHandler(enabled = destination != null) { close() }
    if (snapshot != null) {
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
            TextButton(onClick = { search = true }) { Text(stringResource(R.string.quick_search)) }
            for (id in listOf(R.string.decks_tab, R.string.activity_tab)) {
                TextButton(onClick = { destination = Destination.Section(id) }) { Text(stringResource(id)) }
            }
        }
        if (search) {
            QuickSearch(model, snapshot, sections, { search = false }) {
                search = false
                if (it is Destination.Section && it.label != R.string.decks_tab && it.label != R.string.activity_tab) {
                    close()
                    section(it.label)
                } else {
                    destination = it
                }
            }
        }
    }
    val target = destination
    if (snapshot == null || target == null) {
        content()
        return
    }
    when (target) {
        is Destination.Section -> if (target.label == R.string.activity_tab) {
            ActivityScreen(model.repository)
        } else {
            DecksScreen(model, snapshot)
        }
        is Destination.Deck -> DecksScreen(model, snapshot, target.id)
        is Destination.Album -> GalleryScreen(model, snapshot, {}, album = target.code, back = close)
        is Destination.Card -> VariantDetails(model, snapshot.source, target.variant, back = close)
    }
}
