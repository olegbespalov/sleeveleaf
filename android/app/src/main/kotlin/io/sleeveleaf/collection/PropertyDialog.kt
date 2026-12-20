package io.sleeveleaf.collection

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import io.sleeveleaf.scanner.R

@Composable
internal fun PropertyDialog(
    initial: Properties,
    options: PropertyChoices,
    close: () -> Unit,
    apply: (Properties) -> Unit
) {
    var draft by remember { mutableStateOf(initial) }
    val valid = draft.mana.valid(true) && draft.power.valid() && draft.toughness.valid()
    AlertDialog(
        onDismissRequest = close,
        title = { Text(stringResource(R.string.card_properties)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    draft.rules,
                    { draft = draft.copy(rules = it) },
                    label = { Text(stringResource(R.string.card_rules)) },
                    maxLines = 3
                )
                PropertyChoice(R.string.prop_keyword, options.keywords, draft.keyword) {
                    draft = draft.copy(keyword = it)
                }
                PropertyChoice(R.string.prop_subtype, options.subtypes, draft.subtype) {
                    draft = draft.copy(subtype = it)
                }
                if (options.mana) {
                    RangeFields(R.string.prop_mana, draft.mana, false) { draft = draft.copy(mana = it) }
                }
                if (options.combat) {
                    RangeFields(R.string.prop_power, draft.power, true) { draft = draft.copy(power = it) }
                    RangeFields(R.string.prop_toughness, draft.toughness, true) { draft = draft.copy(toughness = it) }
                }
                if (!valid) Text(stringResource(R.string.prop_invalid), color = MaterialTheme.colorScheme.error)
                TextButton(onClick = { draft = Properties() }) { Text(stringResource(R.string.filter_clear)) }
            }
        },
        confirmButton = {
            TextButton(onClick = { apply(draft) }, enabled = valid) { Text(stringResource(R.string.prop_apply)) }
        },
        dismissButton = { TextButton(onClick = close) { Text(stringResource(R.string.cancel)) } }
    )
}

@Composable
private fun PropertyChoice(title: Int, choices: Set<String>, current: String?, update: (String?) -> Unit) {
    if (choices.isEmpty() && current == null) return
    var show by remember { mutableStateOf(false) }
    TextButton(onClick = { show = true }, modifier = Modifier.fillMaxWidth()) {
        Text(stringResource(title), Modifier.weight(1f))
        Text(current ?: stringResource(R.string.gallery_all))
    }
    if (show) {
        ChoiceDialog(
            title,
            listOf(null) + choices,
            current,
            { it ?: stringResource(R.string.gallery_all) },
            { show = false },
            searchable = true
        ) {
            update(it)
            show = false
        }
    }
}

@Composable
private fun RangeFields(title: Int, bounds: Bounds, combat: Boolean, update: (Bounds) -> Unit) {
    Text(stringResource(title), style = MaterialTheme.typography.titleSmall)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedTextField(
            bounds.low,
            { update(bounds.copy(low = it)) },
            Modifier.weight(1f),
            enabled = !bounds.variable,
            singleLine = true,
            label = { Text(stringResource(R.string.prop_low)) }
        )
        OutlinedTextField(
            bounds.high,
            { update(bounds.copy(high = it)) },
            Modifier.weight(1f),
            enabled = !bounds.variable,
            singleLine = true,
            label = { Text(stringResource(R.string.prop_high)) }
        )
    }
    if (combat) {
        FilterChip(bounds.variable, { update(Bounds(variable = !bounds.variable)) }, {
            Text(stringResource(R.string.prop_variable))
        })
    }
}
