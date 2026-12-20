package io.sleeveleaf.collection

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.TextPicker
import io.sleeveleaf.scanner.finishLabel
import io.sleeveleaf.scanner.languageLabel
import java.util.UUID

@Composable
internal fun PendingEdits(model: CollectionPairingModel, openSync: () -> Unit) {
    val pending = model.repository.pending.collectionState()
    val count = pending?.getOrNull()?.size ?: 0
    if (count > 0) TextButton(onClick = openSync) { Text(stringResource(R.string.edit_pending, count)) }
    if (pending?.isFailure == true) Text(stringResource(R.string.collection_data_error))
}

@Composable
internal fun AddCardButton(model: CollectionPairingModel, source: Source, modifier: Modifier = Modifier) {
    var adding by rememberSaveable(source) { mutableStateOf(false) }
    FloatingActionButton(
        onClick = { adding = true },
        modifier = modifier,
        shape = CircleShape,
        containerColor = MaterialTheme.colorScheme.primary,
        contentColor = MaterialTheme.colorScheme.onPrimary
    ) {
        Icon(painterResource(R.drawable.gallery_add), stringResource(R.string.manual_add))
    }
    if (adding) {
        val id = rememberSaveable(source) { UUID.randomUUID() }
        val state by model.manualSave.collectAsStateWithLifecycle()
        val status = state?.takeIf { it.first == id }?.second
        LaunchedEffect(status) { if (status == ManualSave.SAVED) adding = false }
        ManualDialog(status, { adding = false }) { card -> model.addManual(id, source, card) }
    }
}

@Composable
private fun ManualDialog(status: ManualSave?, dismiss: () -> Unit, save: (ManualCard) -> Unit) {
    val editable = status == null || status == ManualSave.FAILED
    var name by rememberSaveable { mutableStateOf("") }
    var set by rememberSaveable { mutableStateOf("") }
    var number by rememberSaveable { mutableStateOf("") }
    var language by rememberSaveable { mutableStateOf("") }
    var finish by rememberSaveable { mutableStateOf(Finish.NONFOIL) }
    var count by rememberSaveable { mutableStateOf("1") }
    val card = ManualCard(
        name.trim(),
        language.trim(),
        finish,
        count.toIntOrNull() ?: 0,
        set.trim().lowercase().ifEmpty { null },
        collectorNumber = number.trim().trimStart('#').ifEmpty { null }
    )
    AlertDialog(
        onDismissRequest = { if (editable) dismiss() },
        title = { Text(stringResource(R.string.manual_add)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Field(R.string.edit_name, name, editable) { name = it }
                Field(R.string.edit_set, set, editable) { set = it }
                Field(R.string.edit_number, number, editable) { number = it }
                Field(R.string.edit_language, language, editable) { language = it }
                val choices = Finish.entries.map { it.name to finishLabel(it.name.lowercase()) }
                TextPicker(stringResource(R.string.finish), finish.name, choices, editable) {
                    finish = Finish.valueOf(it)
                }
                QuantityField(count, Modifier.fillMaxWidth(), editable) { count = it }
                if (status == ManualSave.FAILED) Text(stringResource(R.string.edit_failed))
            }
        },
        confirmButton = {
            Button(onClick = { save(card) }, enabled = editable && card.valid()) {
                Text(stringResource(R.string.edit_add_collection))
            }
        },
        dismissButton = {
            TextButton(onClick = dismiss, enabled = editable) { Text(stringResource(R.string.cancel)) }
        }
    )
}

@Composable
private fun Field(label: Int, value: String, enabled: Boolean, update: (String) -> Unit) {
    OutlinedTextField(value, update, Modifier.fillMaxWidth(), enabled = enabled, singleLine = true, label = {
        Text(stringResource(label))
    })
}

@Composable
private fun QuantityField(count: String, modifier: Modifier, enabled: Boolean = true, update: (String) -> Unit) {
    OutlinedTextField(
        count,
        { if (it.length <= 7 && it.all(Char::isDigit)) update(it) },
        modifier,
        enabled = enabled,
        label = { Text(stringResource(R.string.edit_quantity)) },
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
        isError = count.toIntOrNull() !in 1..MAX_QUANTITY
    )
}

@Composable
internal fun QuantityControls(
    model: CollectionPairingModel,
    source: Source,
    position: Position,
    item: PendingEdit?,
    openSync: () -> Unit
) {
    if (item?.review == true) {
        TextButton(onClick = openSync) { Text(stringResource(R.string.edit_review)) }
        return
    }
    if (item != null) Text(stringResource(R.string.edit_local), color = MaterialTheme.colorScheme.primary)
    var editing by rememberSaveable(position.quantity) { mutableStateOf(false) }
    var removing by rememberSaveable(position) { mutableStateOf(false) }
    val minus = stringResource(R.string.edit_minus)
    val plus = stringResource(R.string.add_one)
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(
            onClick = {
                if (position.quantity == 1) removing = true else model.edit { adjust(source, position, -1) }
            },
            modifier = Modifier.semantics { contentDescription = minus }
        ) { Text("−") }
        val description = stringResource(R.string.edit_exact, position.quantity)
        FilledTonalButton(
            onClick = { editing = true },
            modifier = Modifier.weight(1f).semantics { contentDescription = description }
        ) { Text(position.quantity.toString(), style = MaterialTheme.typography.titleMedium) }
        OutlinedButton(
            onClick = { model.edit { adjust(source, position, 1) } },
            enabled = position.quantity < MAX_QUANTITY,
            modifier = Modifier.semantics { contentDescription = plus }
        ) { Text("+") }
    }
    fun submit(value: Int) {
        model.edit { enqueue(Edit(source, UUID.randomUUID(), position.changeTo(value))) }
    }
    if (editing) {
        var count by rememberSaveable { mutableStateOf(position.quantity.toString()) }
        val value = count.toIntOrNull()
        AlertDialog(
            onDismissRequest = { editing = false },
            title = { Text(stringResource(R.string.edit_quantity)) },
            text = { QuantityField(count, Modifier.fillMaxWidth()) { count = it } },
            confirmButton = {
                Button(
                    enabled = value != null && value in 1..MAX_QUANTITY && value != position.quantity,
                    onClick = {
                        if (value != null) submit(value)
                        editing = false
                    }
                ) { Text(stringResource(R.string.edit_save)) }
            },
            dismissButton = {
                TextButton(onClick = { editing = false }) { Text(stringResource(R.string.cancel)) }
            }
        )
    }
    TextButton(onClick = { removing = true }) {
        Text(stringResource(R.string.edit_remove), color = MaterialTheme.colorScheme.error)
    }
    if (removing) {
        val affected = if (item?.sent == true) {
            position.copy(quantity = item.edit.change.quantity)
        } else {
            item?.original ?: position
        }
        RemovalDialog(affected, { removing = false }) {
            removing = false
            submit(0)
        }
    }
}

@Composable
private fun Identity(position: Position) {
    Text(position.printedName ?: position.name, style = MaterialTheme.typography.titleMedium)
    printingLabel(position)?.let { Text(it) }
    Text(position.key.printingId, style = MaterialTheme.typography.bodySmall)
    Text(languageLabel(position.key.language) + " · " + finishLabel(position.key.finish.name.lowercase()))
    position.location?.let { Text(stringResource(R.string.collection_location, it)) }
}

@Composable
private fun RemovalDialog(position: Position, dismiss: () -> Unit, confirm: () -> Unit) {
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text(stringResource(R.string.edit_confirm, position.quantity)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Identity(position)
                Text(stringResource(if (position.inDeck) R.string.edit_decks else R.string.edit_no_decks))
            }
        },
        confirmButton = { TextButton(onClick = confirm) { Text(stringResource(R.string.edit_remove)) } },
        dismissButton = { TextButton(onClick = dismiss) { Text(stringResource(R.string.cancel)) } }
    )
}

@Composable
internal fun PendingChanges(model: CollectionPairingModel, source: Source, busy: Boolean) {
    val result = model.repository.pending.collectionState()
    if (result?.isFailure == true) Text(stringResource(R.string.collection_data_error))
    val items = result?.getOrNull().orEmpty()
    if (items.isEmpty()) return
    Text(stringResource(R.string.edit_pending, items.size), style = MaterialTheme.typography.titleLarge)
    val groups = items.groupBy {
        when {
            it.awaitingSnapshot -> R.string.sync_waiting
            it.review -> R.string.sync_review
            it.sent -> R.string.sync_waiting
            else -> R.string.sync_ready
        }
    }
    for (label in listOf(R.string.sync_review, R.string.sync_waiting, R.string.sync_ready)) {
        val changes = groups[label] ?: continue
        Text(stringResource(label), style = MaterialTheme.typography.titleMedium)
        for (item in changes) {
            key(item.edit.operationId) {
                ElevatedCard(Modifier.fillMaxWidth()) {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Identity(item.display())
                        val id = item.edit.operationId
                        if (item.awaitingSnapshot) {
                            Text(stringResource(R.string.edit_counts, item.original?.quantity ?: 0, item.desired))
                            if (!busy) Text(stringResource(R.string.edit_waiting))
                        } else if (item.review) {
                            Review(item, busy) { change ->
                                val replacement = change?.let { Edit(source, UUID.randomUUID(), it) }
                                model.edit { resolve(id, replacement) }
                            }
                        } else {
                            Text(stringResource(R.string.edit_counts, item.original?.quantity ?: 0, item.desired))
                            if (item.desired == 0) Text(stringResource(R.string.edit_removal))
                            if (!item.sent) {
                                TextButton(onClick = { model.edit { cancelUnsent(id) } }) {
                                    Text(stringResource(R.string.edit_cancel))
                                }
                            } else if (!busy) {
                                Text(stringResource(R.string.edit_waiting))
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Review(item: PendingEdit, busy: Boolean, resolve: (Change?) -> Unit) {
    val current = item.current
    val message = when (item.outcome) {
        is Outcome.Restored -> R.string.collection_generation_changed
        is Outcome.Rejected -> R.string.edit_rejected
        else -> R.string.edit_conflict
    }
    Text(stringResource(message), color = MaterialTheme.colorScheme.error)
    Text(stringResource(R.string.edit_counts, item.original?.quantity ?: 0, item.desired))
    if (current != null) {
        Text(stringResource(R.string.edit_desktop, current.quantity))
        if (current.location != item.original?.location) {
            current.location?.let { Text(stringResource(R.string.collection_location, it)) }
        }
        if (current.inDeck && item.desired == 0) Text(stringResource(R.string.edit_decks))
    } else if (item.original != null) {
        Text(stringResource(R.string.edit_missing))
    }
    TextButton(onClick = { resolve(null) }, enabled = !busy) { Text(stringResource(R.string.edit_keep)) }
    val change = item.edit.change
    if (item.outcome is Outcome.Rejected) return
    if (current != null) {
        var confirm by remember(current) { mutableStateOf(false) }
        Button(onClick = {
            if (item.desired == 0) confirm = true else resolve(current.changeTo(item.desired))
        }, enabled = !busy) {
            Text(
                if (item.desired == 0) {
                    stringResource(R.string.edit_remove)
                } else {
                    stringResource(R.string.edit_apply, item.desired)
                }
            )
        }
        if (confirm) {
            RemovalDialog(current, { confirm = false }) {
                confirm = false
                resolve(current.changeTo(0))
            }
        }
    } else if (change is Change.Add && item.desired > 0) {
        Button(
            onClick = { resolve(Change.Add(change.card.copy(quantity = item.desired))) },
            enabled = !busy
        ) { Text(stringResource(R.string.edit_add_again)) }
    }
}
