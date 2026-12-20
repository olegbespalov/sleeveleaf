package io.sleeveleaf.scanner

import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val PROJECT_URL = "https://github.com/olegbespalov/sleeveleaf"

private enum class License(val title: Int, val asset: String) {
    App(R.string.about_app_license, "LICENSE"),
    Scanner(R.string.about_scanner_license, "tessdata/LICENSE")
}

@Composable
internal fun AboutDialog(close: () -> Unit) {
    var license by rememberSaveable { mutableStateOf<License?>(null) }
    val scroll = rememberScrollState()
    val back = { if (license == null) close() else license = null }
    Dialog(onDismissRequest = back, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize()) {
            Column(Modifier.systemBarsPadding()) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    TextButton(onClick = back) { Text(stringResource(R.string.about_back)) }
                    Text(
                        stringResource(license?.title ?: R.string.about_title),
                        style = MaterialTheme.typography.titleLarge
                    )
                }
                HorizontalDivider()
                val selected = license
                if (selected == null) {
                    Column(
                        Modifier.fillMaxWidth().verticalScroll(scroll).padding(22.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        Overview()
                        for (item in License.entries) {
                            OutlinedButton(onClick = { license = item }) { Text(stringResource(item.title)) }
                        }
                    }
                } else {
                    LicenseText(selected)
                }
            }
        }
    }
}

@Composable
private fun Overview() {
    val typography = MaterialTheme.typography
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Image(painterResource(R.drawable.sleeveleaf_brand), contentDescription = null, modifier = Modifier.size(52.dp))
        Column {
            Text(stringResource(R.string.about_brand), style = typography.headlineMedium)
            Text(stringResource(R.string.about_version, BuildConfig.VERSION_NAME), style = typography.bodyMedium)
        }
    }
    Text(stringResource(R.string.about_collection))
    Text(stringResource(R.string.about_scanner))
    val uriHandler = LocalUriHandler.current
    var failed by remember { mutableStateOf(false) }
    OutlinedButton(onClick = {
        try {
            uriHandler.openUri(PROJECT_URL)
            failed = false
        } catch (_: IllegalArgumentException) {
            failed = true
        }
    }) { Text(stringResource(R.string.about_github)) }
    if (failed) Text(stringResource(R.string.about_open_failed, PROJECT_URL), color = MaterialTheme.colorScheme.error)
    HorizontalDivider()
    Text(stringResource(R.string.about_sources), style = typography.titleLarge)
    Text(stringResource(R.string.about_scryfall))
    Text(stringResource(R.string.about_cardmarket))
    Text(stringResource(R.string.about_tesseract))
    Text(stringResource(R.string.about_fan_title), style = typography.titleMedium)
    Text(stringResource(R.string.about_fan_notice), style = typography.bodySmall)
    HorizontalDivider()
    Text(stringResource(R.string.about_licenses), style = typography.titleLarge)
}

@Composable
private fun LicenseText(license: License) {
    val assets = LocalContext.current.assets
    val error = stringResource(R.string.about_license_failed)
    val paragraphs by produceState(emptyList<String>(), license, error) {
        value = withContext(Dispatchers.IO) {
            try {
                // Reflow the fixed-width source paragraphs to fit the phone and its text size.
                assets.open(license.asset).bufferedReader().use { it.readText() }
                    .trim().split(Regex("\\r?\\n\\s*\\r?\\n"))
                    .map { paragraph -> paragraph.lines().joinToString(" ") { it.trim() } }
            } catch (_: IOException) {
                listOf(error)
            }
        }
    }
    LazyColumn(contentPadding = PaddingValues(22.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        items(paragraphs) { Text(it, style = MaterialTheme.typography.bodyMedium) }
    }
}
