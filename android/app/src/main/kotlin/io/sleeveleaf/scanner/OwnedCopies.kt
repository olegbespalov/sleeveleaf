package io.sleeveleaf.scanner

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.res.stringResource
import io.sleeveleaf.collection.ConfirmedCollectionRepository
import io.sleeveleaf.collection.collectionState

@Composable
internal fun OwnedCopies(repository: ConfirmedCollectionRepository, set: String, number: String) {
    val result = key(repository, set, number) {
        remember { repository.ownedAt(set, number) }.collectionState()
    } ?: return
    if (result.isFailure) {
        Text(stringResource(R.string.collection_data_error))
        return
    }
    val rows = result.getOrNull()
    if (rows == null) {
        Text(stringResource(R.string.scan_no_snapshot), style = MaterialTheme.typography.bodySmall)
        return
    }
    Text(
        stringResource(R.string.scan_owned, rows.sumOf { it.quantity.toLong() }),
        style = MaterialTheme.typography.titleMedium
    )
    val groups = remember(rows) { rows.groupBy { Triple(it.key.language, it.key.finish, it.location) } }
    for ((variant, positions) in groups) {
        val (language, finish, location) = variant
        val label = stringResource(
            R.string.row_details,
            languageLabel(language),
            finishLabel(finish.name.lowercase()),
            positions.sumOf { it.quantity.toLong() }
        )
        Text(listOfNotNull(label, location).joinToString(" · "), style = MaterialTheme.typography.bodyMedium)
    }
}
