package io.sleeveleaf.scanner

import android.text.format.Formatter
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.sleeveleaf.collection.CollectionPairingModel
import io.sleeveleaf.collection.ConnectionSettings
import java.text.NumberFormat

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SettingsSheet(
    collection: CollectionPairingModel,
    appearance: Appearance,
    update: (Appearance) -> Unit,
    onLanguage: (UiLanguage) -> Unit,
    close: () -> Unit
) {
    ModalBottomSheet(
        onDismissRequest = close,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState())
                .padding(start = 22.dp, end = 22.dp, bottom = 22.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    stringResource(R.string.settings_title),
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.headlineSmall
                )
                TextButton(onClick = close) { Text(stringResource(R.string.settings_done)) }
            }
            Text(stringResource(R.string.settings_appearance), style = MaterialTheme.typography.titleLarge)
            Column {
                Text(stringResource(R.string.settings_theme), style = MaterialTheme.typography.titleMedium)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (mode in ThemeMode.entries) {
                        FilterChip(
                            selected = mode == appearance.theme,
                            onClick = { update(appearance.copy(theme = mode)) },
                            label = { Text(stringResource(mode.label)) }
                        )
                    }
                }
            }
            Column {
                val language = UiLocalization.language(LocalContext.current)
                Text(stringResource(R.string.settings_language), style = MaterialTheme.typography.titleMedium)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (item in UiLanguage.entries) {
                        FilterChip(
                            selected = language == item,
                            onClick = { onLanguage(item) },
                            label = { Text(stringResource(item.label)) }
                        )
                    }
                }
            }
            TextSize(appearance.percent) { update(appearance.copy(percent = it)) }
            HorizontalDivider()
            Text(stringResource(R.string.manage_device), style = MaterialTheme.typography.titleLarge)
            CacheSettings(collection)
            ConnectionSettings(collection)
            HorizontalDivider()
            var about by rememberSaveable { mutableStateOf(false) }
            OutlinedButton(onClick = { about = true }) { Text(stringResource(R.string.about_title)) }
            if (about) AboutDialog { about = false }
        }
    }
}

@Composable
private fun TextSize(percent: Int, update: (Int) -> Unit) {
    val smaller = stringResource(R.string.settings_smaller)
    val larger = stringResource(R.string.settings_larger)
    val format = NumberFormat.getPercentInstance(LocalConfiguration.current.locales[0])
    val sizes = Appearance.sizes
    Text(stringResource(R.string.settings_text_size), style = MaterialTheme.typography.titleMedium)
    Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
        OutlinedButton(
            onClick = { update(percent - sizes.step) },
            enabled = percent > sizes.first,
            modifier = Modifier.semantics { contentDescription = smaller }
        ) { Text("−") }
        Text(format.format(percent / 100.0), Modifier.semantics { liveRegion = LiveRegionMode.Polite })
        OutlinedButton(
            onClick = { update(percent + sizes.step) },
            enabled = percent < sizes.last,
            modifier = Modifier.semantics { contentDescription = larger }
        ) { Text("+") }
    }
}

@Composable
private fun CacheSettings(collection: CollectionPairingModel) {
    val state by collection.screen.collectAsStateWithLifecycle()
    val bytes by collection.artwork.sizeBytes.collectAsStateWithLifecycle(initialValue = null)
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(stringResource(R.string.settings_cache), Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
        bytes?.let { Text(Formatter.formatShortFileSize(LocalContext.current, it)) }
    }
    Text(stringResource(R.string.settings_cache_note), style = MaterialTheme.typography.bodyMedium)
    OutlinedButton(onClick = collection::clearArtwork, enabled = !state.busy && (bytes ?: 0) > 0) {
        Text(stringResource(R.string.art_clear))
    }
    if (state.notice == R.string.art_clear_failed) {
        Text(stringResource(R.string.art_clear_failed), color = MaterialTheme.colorScheme.error)
    }
}
