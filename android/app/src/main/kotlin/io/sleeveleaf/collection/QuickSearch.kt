package io.sleeveleaf.collection

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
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
import androidx.compose.runtime.saveable.rememberSaveable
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
    var query by rememberSaveable { mutableStateOf("") }
    var expanded by rememberSaveable(query) { mutableStateOf(false) }
    val scroll = key(query) { rememberLazyListState() }
    val results by key(query) {
        produceState<List<Hit>?>(null, cards, albums, decks, sections, expanded) {
            if (cards == null || albums == null || decks == null) return@produceState
            if (query.isNotBlank() && !expanded) delay(100)
            value = withContext(Dispatchers.Default) {
                navigate(
                    query,
                    cards.getOrNull().orEmpty(),
                    albums.getOrNull()?.albums.orEmpty(),
                    decks.getOrNull().orEmpty(),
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
                    cards == null || albums == null || decks == null || results == null -> LinearProgressIndicator()
                    matches.isEmpty() -> Text(stringResource(R.string.quick_empty), Modifier.padding(12.dp))
                }
                if (results != null) {
                    LazyColumn(Modifier.weight(1f, fill = false), state = scroll) {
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
                                                if (card?.reference ==
                                                    true
                                                ) {
                                                    Text(stringResource(R.string.art_reference))
                                                }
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
                }
                TextButton(onClick = close) { Text(stringResource(R.string.cancel)) }
            }
        }
    }
}
