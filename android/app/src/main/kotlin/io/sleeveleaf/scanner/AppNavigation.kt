package io.sleeveleaf.scanner

import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.sleeveleaf.collection.ActivityScreen
import io.sleeveleaf.collection.CollectionPairingApp
import io.sleeveleaf.collection.CollectionPairingModel
import io.sleeveleaf.collection.ConfirmedSnapshot
import io.sleeveleaf.collection.DecksScreen
import io.sleeveleaf.collection.Destination
import io.sleeveleaf.collection.GalleryScreen
import io.sleeveleaf.collection.NoCollection
import io.sleeveleaf.collection.QuickSearch
import io.sleeveleaf.collection.SetsScreen
import io.sleeveleaf.collection.VariantDetails
import io.sleeveleaf.collection.collectionState
import kotlinx.serialization.json.Json

private enum class Section(val label: Int, val icon: Int) {
    Collection(R.string.collection_tab, R.drawable.nav_collection),
    Sets(R.string.sets_tab, R.drawable.nav_sets),
    Decks(R.string.decks_tab, R.drawable.nav_decks),
    Scanner(R.string.scanner_tab, R.drawable.nav_scan)
}

private val LocalActions = staticCompositionLocalOf<@Composable () -> Unit> { {} }

@Composable
internal fun PageHeader(
    title: String,
    back: (() -> Unit)? = null,
    backLabel: Int = R.string.back_library,
    leadingAction: @Composable () -> Unit = {}
) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 60.dp).padding(start = if (back == null) 16.dp else 4.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (back != null) {
            IconButton(onClick = back) {
                Icon(painterResource(R.drawable.nav_back), stringResource(backLabel))
            }
        }
        Text(
            title,
            Modifier.weight(1f).semantics { heading() },
            style = MaterialTheme.typography.titleLarge,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis
        )
        leadingAction()
        LocalActions.current()
    }
}

@Composable
private fun AppActions(
    model: CollectionPairingModel,
    available: Boolean,
    search: () -> Unit,
    openSync: () -> Unit,
    history: () -> Unit,
    settings: () -> Unit
) {
    val count = model.repository.pending.collectionState()?.getOrNull()?.size ?: 0
    var menu by remember { mutableStateOf(false) }
    if (available) {
        IconButton(onClick = search) {
            Icon(painterResource(R.drawable.nav_search), stringResource(R.string.quick_search))
        }
    }
    val description = if (count > 0) stringResource(R.string.edit_pending, count) else null
    IconButton(
        onClick = openSync,
        modifier = Modifier.semantics {
            if (description != null) stateDescription = description
        }
    ) {
        BadgedBox(badge = {
            if (count > 0) {
                val text = if (count > 99) stringResource(R.string.nav_many_edits) else count.toString()
                Badge(Modifier.clearAndSetSemantics {}) { Text(text) }
            }
        }) { Icon(painterResource(R.drawable.nav_sync), stringResource(R.string.sync_tab)) }
    }
    Box {
        IconButton(onClick = { menu = true }) {
            Icon(painterResource(R.drawable.nav_more), stringResource(R.string.nav_more))
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            DropdownMenuItem(
                text = { Text(stringResource(R.string.activity_tab)) },
                enabled = available,
                onClick = {
                    menu = false
                    history()
                }
            )
            DropdownMenuItem(
                text = { Text(stringResource(R.string.settings_title)) },
                leadingIcon = { Icon(painterResource(R.drawable.settings_gear), null) },
                onClick = {
                    menu = false
                    settings()
                }
            )
        }
    }
}

@Composable
internal fun SleeveleafApp(
    scanner: ScannerModel,
    collection: CollectionPairingModel,
    onUiLanguage: (UiLanguage) -> Unit,
    openSettings: () -> Unit
) {
    val context = LocalContext.current
    val prefs = remember(context) { context.getSharedPreferences("navigation", Context.MODE_PRIVATE) }
    var finished by remember { mutableStateOf(prefs.getBoolean("introduced", false)) }
    val connection by collection.screen.collectAsStateWithLifecycle()
    val scan by scanner.screen.collectAsStateWithLifecycle()
    val saved = collection.repository.confirmed.collectionState()
    fun finishSetup() {
        prefs.edit { putBoolean("introduced", true) }
        finished = true
    }
    Column(Modifier.fillMaxSize().systemBarsPadding()) {
        if (saved == null || !finished && (connection.busy && !connection.readable || scan.busy && !scan.operational)) {
            LinearProgressIndicator(Modifier.fillMaxWidth())
            return@Column
        }
        val snapshot = saved.getOrNull()
        if (!finished) {
            if (saved.isSuccess && snapshot == null && connection.readable && !connection.paired &&
                scan.operational && scan.draft.index == null && scan.draft.lines.isEmpty()
            ) {
                BackHandler { finishSetup() }
                CollectionPairingApp(collection, onSkip = ::finishSetup, settings = openSettings)
                return@Column
            }
            LaunchedEffect(Unit) { finishSetup() }
        }
        key(snapshot?.source) {
            LibraryNavigation(
                collection,
                snapshot,
                saved.isFailure,
                openSettings,
                scanning = scan.review != null,
                scanner = { camera, setCamera, sync ->
                    ScannerApp(scanner, collection, onUiLanguage, camera, setCamera, sync)
                }
            )
        }
    }
}

private val stackSaver = Saver<List<Destination>, String>(
    save = { Json.encodeToString(it) },
    restore = { Json.decodeFromString(it) }
)

@Composable
internal fun LibraryNavigation(
    model: CollectionPairingModel,
    snapshot: ConfirmedSnapshot?,
    failed: Boolean,
    settings: () -> Unit,
    scanning: Boolean,
    scanner: @Composable (Boolean, (Boolean) -> Unit, () -> Unit) -> Unit
) {
    var section by rememberSaveable { mutableStateOf(Section.Collection) }
    var stack by rememberSaveable(stateSaver = stackSaver) { mutableStateOf(emptyList<Destination>()) }
    val screens = rememberSaveableStateHolder()
    var camera by rememberSaveable { mutableStateOf(false) }
    val target = stack.lastOrNull()
    val immersive = target == null && section == Section.Scanner && (scanning || camera)
    fun pop() {
        if (stack.isNotEmpty()) {
            screens.removeState(stack.size)
            stack = stack.dropLast(1)
        } else {
            section = Section.Collection
        }
    }
    fun switchTab(next: Section) {
        for (depth in 1..stack.size) screens.removeState(depth)
        stack = emptyList()
        section = next
    }
    fun open(id: Int) {
        stack = stack + Destination.Section(id)
    }
    val sync = { open(R.string.sync_tab) }
    BackHandler(enabled = target != null || section != Section.Collection) { pop() }
    Column(Modifier.fillMaxSize().imePadding()) {
        Column(Modifier.weight(1f).fillMaxWidth()) {
            screens.SaveableStateProvider(if (target == null) section.name else stack.size) {
                var searching by rememberSaveable { mutableStateOf(false) }
                if (searching && snapshot != null) {
                    val labels = Section.entries.map { it.label } + listOf(R.string.activity_tab, R.string.sync_tab)
                    QuickSearch(
                        model,
                        snapshot,
                        labels.associateWith { stringResource(it) },
                        close = { searching = false }
                    ) { result ->
                        if (result is Destination.Section) {
                            searching = false
                            val tab = Section.entries.find { it.label == result.label }
                            if (tab != null) switchTab(tab) else open(result.label)
                        } else {
                            // Restore this search, including its scroll position, when the result is popped.
                            stack = stack + result
                        }
                    }
                }
                val actions: @Composable () -> Unit = {
                    if (!immersive && target !is Destination.Section) {
                        AppActions(model, snapshot != null, {
                            searching = true
                        }, sync, { open(R.string.activity_tab) }, settings)
                    }
                }
                CompositionLocalProvider(LocalActions provides actions) {
                    when {
                        target is Destination.Section && target.label == R.string.sync_tab ->
                            CollectionPairingApp(model, back = ::pop, settings = settings)
                        target == null && section == Section.Scanner -> scanner(camera, { camera = it }, sync)
                        snapshot == null -> {
                            PageHeader(stringResource(section.label))
                            NoCollection(model, failed, sync)
                        }
                        target is Destination.Card -> VariantDetails(
                            model,
                            snapshot.source,
                            target.variant,
                            openSync = sync,
                            back = ::pop
                        )
                        target is Destination.Album -> GalleryScreen(
                            model,
                            snapshot,
                            sync,
                            album = target.code,
                            back = ::pop
                        )
                        target is Destination.Deck -> DecksScreen(model, snapshot, sync, target.id, ::pop)
                        target is Destination.Section -> {
                            PageHeader(stringResource(R.string.activity_tab), ::pop)
                            ActivityScreen(model.repository)
                        }
                        section == Section.Decks -> DecksScreen(model, snapshot, sync)
                        section == Section.Sets -> SetsScreen(model, snapshot, sync)
                        else -> GalleryScreen(model, snapshot, sync)
                    }
                }
            }
        }
        if (!immersive && target == null) {
            NavigationBar(windowInsets = WindowInsets(0)) {
                for (tab in Section.entries) {
                    NavigationBarItem(
                        selected = section == tab,
                        onClick = { switchTab(tab) },
                        icon = { Icon(painterResource(tab.icon), null) },
                        label = {
                            Text(
                                stringResource(tab.label),
                                textAlign = TextAlign.Center,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    )
                }
            }
        }
    }
}
