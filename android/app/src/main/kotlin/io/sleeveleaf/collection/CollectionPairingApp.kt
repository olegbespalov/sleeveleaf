package io.sleeveleaf.collection

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.sleeveleaf.scanner.CameraScreen
import io.sleeveleaf.scanner.R
import io.sleeveleaf.scanner.Shoot
import java.text.DateFormat
import java.util.Date

@Composable
internal fun CollectionPairingApp(model: CollectionPairingModel) {
    val state by model.screen.collectAsStateWithLifecycle()
    val snapshot = model.repository.confirmed.collectionState()?.getOrNull()
    val context = LocalContext.current
    var camera by rememberSaveable { mutableStateOf(false) }
    var manual by rememberSaveable { mutableStateOf(false) }
    var paste by rememberSaveable { mutableStateOf(false) }
    var confirmRemoval by remember { mutableStateOf(false) }
    var confirmClear by remember { mutableStateOf(false) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { allowed ->
        if (allowed) camera = true else model.notice(R.string.camera_permission)
    }
    BackHandler(enabled = camera) { camera = false }
    if (camera) {
        CameraScreen(Shoot.CollectionPair, onClose = { camera = false }, onError = {
            camera = false
            model.notice(it)
        }) { picture ->
            camera = false
            model.pair(picture)
        }
        return
    }

    if (manual) {
        AddressDialog({ manual = false }) {
            manual = false
            model.sync(it)
        }
    }

    if (paste) {
        CollectionCodeDialog(
            onDismiss = { paste = false },
            onSubmit = {
                paste = false
                model.pair(it)
            }
        )
    }

    if (confirmRemoval) {
        AlertDialog(
            onDismissRequest = { confirmRemoval = false },
            title = { Text(stringResource(R.string.collection_remove_copy)) },
            text = { Text(stringResource(R.string.collection_copy_warning)) },
            confirmButton = {
                TextButton(onClick = {
                    confirmRemoval = false
                    model.clearLocalCopy()
                }) { Text(stringResource(R.string.collection_remove_copy)) }
            },
            dismissButton = {
                TextButton(onClick = { confirmRemoval = false }) { Text(stringResource(R.string.cancel)) }
            }
        )
    }

    if (confirmClear) {
        AlertDialog(
            onDismissRequest = { confirmClear = false },
            title = { Text(stringResource(R.string.collection_clear_title)) },
            text = { Text(stringResource(R.string.collection_clear_warning)) },
            confirmButton = {
                TextButton(onClick = {
                    confirmClear = false
                    model.clear()
                }) { Text(stringResource(R.string.collection_clear)) }
            },
            dismissButton = {
                TextButton(onClick = { confirmClear = false }) { Text(stringResource(R.string.cancel)) }
            }
        )
    }

    Column(
        Modifier.fillMaxSize().systemBarsPadding().verticalScroll(rememberScrollState()).padding(22.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        Text(stringResource(R.string.collection_sharing), style = MaterialTheme.typography.headlineLarge)
        snapshot?.let {
            val locale = LocalConfiguration.current.locales[0]
            val timestamp = remember(it.syncedAtMillis, locale) {
                DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT, locale)
                    .format(Date(it.syncedAtMillis))
            }
            Text(stringResource(R.string.collection_last_sync, timestamp))
        }
        if (state.busy) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (state.readable && !state.paired && !state.busy) {
            Text(stringResource(R.string.collection_pair_help))
        }
        state.notice?.let {
            Text(stringResource(it), Modifier.semantics { liveRegion = LiveRegionMode.Polite })
        }
        if (state.paired) {
            if (state.notice == null) Text(stringResource(R.string.collection_saved))
            Button(onClick = { model.sync() }, enabled = !state.busy) {
                Text(stringResource(R.string.collection_sync_now))
            }
            TextButton(onClick = { manual = true }, enabled = !state.busy) {
                Text(stringResource(R.string.collection_manual_address))
            }
        }
        if (snapshot != null) {
            TextButton(onClick = model::clearArtwork, enabled = !state.busy) {
                Text(stringResource(R.string.art_clear))
            }
        }
        snapshot?.let { PendingChanges(model, it.source, state.busy) }
        if (state.readable) {
            OutlinedButton(enabled = !state.busy, onClick = {
                if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                    PackageManager.PERMISSION_GRANTED
                ) {
                    camera = true
                } else {
                    permission.launch(Manifest.permission.CAMERA)
                }
            }) { Text(stringResource(R.string.collection_scan_code)) }
            TextButton(onClick = { paste = true }, enabled = !state.busy) {
                Text(stringResource(R.string.pair_advanced))
            }
        }
        if (snapshot != null) {
            TextButton(onClick = { confirmRemoval = true }, enabled = !state.busy) {
                Text(stringResource(R.string.collection_remove_copy))
            }
        }
        if (state.paired || !state.readable && !state.busy) {
            TextButton(onClick = { confirmClear = true }, enabled = !state.busy) {
                Text(stringResource(R.string.collection_clear))
            }
        }
    }
}

@Composable
private fun CollectionCodeDialog(onDismiss: () -> Unit, onSubmit: (String) -> Unit) {
    var payload by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.pair_advanced)) },
        text = {
            OutlinedTextField(
                value = payload,
                onValueChange = { payload = it.take(4096) },
                label = { Text(stringResource(R.string.paste_pairing)) },
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password)
            )
        },
        confirmButton = {
            TextButton(onClick = { onSubmit(payload.trim()) }, enabled = payload.isNotBlank()) {
                Text(stringResource(R.string.connect))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) }
        }
    )
}

@Composable
private fun AddressDialog(dismiss: () -> Unit, connect: (String) -> Unit) {
    var host by rememberSaveable { mutableStateOf("") }
    var port by rememberSaveable { mutableStateOf("8766") }
    val endpoint = manualEndpoint(host.trim(), port.trim())
    AlertDialog(
        onDismissRequest = dismiss,
        title = { Text(stringResource(R.string.collection_manual_address)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                Text(stringResource(R.string.collection_address_help))
                OutlinedTextField(
                    host,
                    { host = it.take(15) },
                    label = { Text(stringResource(R.string.collection_ip)) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal)
                )
                OutlinedTextField(
                    port,
                    { port = it.take(5) },
                    label = { Text(stringResource(R.string.collection_port)) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number)
                )
            }
        },
        confirmButton = {
            Button(onClick = { endpoint?.let(connect) }, enabled = endpoint != null) {
                Text(stringResource(R.string.collection_sync_now))
            }
        },
        dismissButton = { TextButton(onClick = dismiss) { Text(stringResource(R.string.cancel)) } }
    )
}
