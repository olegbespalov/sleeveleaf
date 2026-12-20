package io.sleeveleaf.scanner

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.os.Bundle
import android.util.Size
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageCapture
import androidx.camera.core.ImageCaptureException
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.Image
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import io.sleeveleaf.collection.CollectionPairingModel
import io.sleeveleaf.collection.CollectionRepository
import java.util.Locale

class MainActivity : ComponentActivity() {
    private val model by viewModels<ScannerModel>()
    private val collectionPairing by viewModels<CollectionPairingModel>()

    override fun attachBaseContext(newBase: Context) {
        super.attachBaseContext(UiLocalization.localizedContext(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val preferences = getSharedPreferences("appearance", MODE_PRIVATE)
        setContent {
            var appearance by remember { mutableStateOf(Appearance.load(preferences)) }
            var settings by rememberSaveable { mutableStateOf(false) }
            val onLanguage = { language: UiLanguage -> UiLocalization.select(this, language) }
            val base = MaterialTheme.typography
            val typography = remember(base, appearance.percent) { base.scaled(appearance.percent) }
            val dark = appearance.theme.isDark(isSystemInDarkTheme())
            LaunchedEffect(dark) {
                val bars = WindowCompat.getInsetsController(window, window.decorView)
                bars.isAppearanceLightStatusBars = !dark
                bars.isAppearanceLightNavigationBars = !dark
            }
            val colors = if (dark) {
                darkColorScheme(
                    primary = Color(0xFFA0CDAC),
                    onPrimary = Color(0xFF07371D),
                    secondary = Color(0xFFBAD0BD),
                    secondaryContainer = Color(0xFF304E3B),
                    onSecondaryContainer = Color(0xFFD8F6DE),
                    surface = Color(0xFF111510),
                    surfaceContainer = Color(0xFF1E251F),
                    surfaceContainerLow = Color(0xFF19201A),
                    surfaceContainerHigh = Color(0xFF29312A),
                    surfaceVariant = Color(0xFF414941),
                    onSurfaceVariant = Color(0xFFC1C9BF)
                )
            } else {
                lightColorScheme(
                    primary = Color(0xFF306546),
                    secondary = Color(0xFF456450),
                    secondaryContainer = Color(0xFFC6EACF),
                    onSecondaryContainer = Color(0xFF163C24),
                    background = Color(0xFFF6F8F3),
                    surface = Color(0xFFF6F8F3),
                    surfaceContainer = Color(0xFFE9EFE7),
                    surfaceContainerLow = Color(0xFFFDFEFA),
                    surfaceContainerHigh = Color(0xFFE3EBE2),
                    surfaceVariant = Color(0xFFDFE5DC),
                    onSurfaceVariant = Color(0xFF414941)
                )
            }
            MaterialTheme(colorScheme = colors, typography = typography) {
                Surface(Modifier.fillMaxSize()) {
                    SleeveleafApp(model, collectionPairing, onLanguage) { settings = true }
                }
                if (settings) {
                    SettingsSheet(
                        collectionPairing,
                        appearance,
                        update = {
                            appearance = it
                            it.save(preferences)
                        },
                        onLanguage = onLanguage,
                        close = { settings = false }
                    )
                }
            }
        }
    }
}

internal enum class Shoot { Card, CollectionPair }

@Composable
internal fun ScannerApp(
    model: ScannerModel,
    collection: CollectionPairingModel,
    onUiLanguage: (UiLanguage) -> Unit,
    camera: Boolean,
    setCamera: (Boolean) -> Unit,
    openSync: () -> Unit
) {
    DisposableEffect(model) { onDispose { model.endSession() } }
    val s by model.screen.collectAsStateWithLifecycle()
    val connection by collection.screen.collectAsStateWithLifecycle()
    val context = LocalContext.current
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { allowed ->
        if (allowed) setCamera(true) else model.notice(R.string.camera_permission)
    }
    fun scan() {
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
            PackageManager.PERMISSION_GRANTED
        ) {
            setCamera(true)
        } else {
            permission.launch(Manifest.permission.CAMERA)
        }
    }

    BackHandler(enabled = camera || s.review != null) {
        if (camera) setCamera(false) else model.dismissReview()
    }
    if (camera) {
        CameraScreen(Shoot.Card, onClose = { setCamera(false) }, onError = {
            setCamera(false)
            model.notice(it)
        }) { picture ->
            setCamera(false)
            model.scan(picture)
        }
        return
    }

    val review = s.review
    val index = s.draft.index
    if (review != null && index != null) {
        ReviewScreen(s, review, index, model, collection.repository)
        return
    }

    PageHeader(stringResource(R.string.scanner_tab), leadingAction = { InterfaceLanguageMenu(onUiLanguage) })
    ScannerDraftList(
        s.draft,
        s.busy,
        model::quantity,
        model::edit,
        header = {
            ScannerHeader(
                s,
                connection.paired,
                connection.busy,
                openSync,
                load = { model.loadSet(collection::scannerSession) },
                scan = ::scan,
                manual = model::manual,
                send = { model.send(collection::scannerSession) }
            )
        },
        footer = {
            Text(stringResource(R.string.offline_note), style = MaterialTheme.typography.bodySmall)
        }
    )
}

@Composable
internal fun ScannerHeader(
    state: ScannerScreen,
    paired: Boolean,
    connecting: Boolean,
    openSync: () -> Unit,
    load: () -> Unit,
    scan: () -> Unit,
    manual: () -> Unit,
    send: () -> Unit
) {
    val draft = state.draft
    val index = draft.index
    val enabled = state.operational && !state.busy
    if (state.busy || connecting && !paired) LinearProgressIndicator(Modifier.fillMaxWidth())
    state.notice?.let { Text(stringResource(it), style = MaterialTheme.typography.bodyMedium) }
    if (index != null) {
        Text(
            stringResource(R.string.set_label, index.code.uppercase(Locale.ROOT), index.name),
            style = MaterialTheme.typography.titleLarge
        )
        if (!draft.pending) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = scan, enabled = enabled) { Text(stringResource(R.string.scan)) }
                OutlinedButton(onClick = manual, enabled = enabled) { Text(stringResource(R.string.manual_add)) }
            }
        }
    }
    if (!paired && !connecting) {
        Text(stringResource(R.string.scan_open_sync))
        Button(onClick = openSync) { Text(stringResource(R.string.connect_phone)) }
    } else if (paired && !draft.pending) {
        if (index == null) {
            Text(stringResource(R.string.scan_instructions))
            Button(onClick = load, enabled = enabled && !connecting) { Text(stringResource(R.string.scan_load)) }
        } else {
            TextButton(onClick = load, enabled = enabled && !connecting) {
                Text(stringResource(if (draft.lines.isEmpty()) R.string.scan_load else R.string.scan_refresh))
            }
        }
    }
    if (state.notice == R.string.sent && paired) {
        OutlinedButton(onClick = openSync) { Text(stringResource(R.string.collection_open_sync)) }
    }
    if (draft.lines.isNotEmpty()) {
        Text(stringResource(R.string.draft_title), style = MaterialTheme.typography.titleMedium)
        val count = draft.lines.sumOf { it.quantity }
        Text(pluralStringResource(R.plurals.draft_count, count, count))
        if (draft.pending && !state.busy && state.notice == null) Text(stringResource(R.string.waiting))
        if (paired) {
            val canSend = enabled && !connecting && draft.canSend
            if (draft.pending) {
                Button(onClick = send, enabled = canSend) { Text(stringResource(R.string.retry)) }
            } else {
                OutlinedButton(onClick = send, enabled = canSend) { Text(stringResource(R.string.send)) }
            }
        }
    } else if (index != null) {
        Text(stringResource(R.string.empty_batch))
    }
}

@Composable
internal fun ScannerDraftList(
    draft: SavedDraft,
    busy: Boolean,
    quantity: (Int, Int) -> Unit,
    edit: (Int) -> Unit,
    header: @Composable () -> Unit,
    footer: @Composable () -> Unit
) {
    LazyColumn(
        Modifier.fillMaxSize(),
        contentPadding = PaddingValues(20.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        item { Column(verticalArrangement = Arrangement.spacedBy(14.dp)) { header() } }
        itemsIndexed(draft.lines) { i, entry ->
            val card = draft.index?.byId?.get(entry.printing) ?: draft.retired[entry.printing]
            ElevatedCard(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(12.dp)) {
                    Text(
                        if (card == null) {
                            entry.printing
                        } else {
                            stringResource(R.string.collector_name, card.number, card.displayName)
                        }
                    )
                    Text(
                        stringResource(
                            R.string.row_details,
                            languageLabel(entry.language),
                            finishLabel(entry.finish),
                            entry.quantity
                        ),
                        style = MaterialTheme.typography.bodySmall
                    )
                    if (!draft.pending && draft.unavailable(entry)) {
                        Text(stringResource(R.string.scan_printing_missing), color = MaterialTheme.colorScheme.error)
                    }
                    if (!draft.pending) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            TextButton(onClick = {
                                quantity(i, -1)
                            }, enabled = !busy) { Text(stringResource(R.string.reduce)) }
                            TextButton(onClick = {
                                quantity(i, 1)
                            }, enabled = !busy) { Text(stringResource(R.string.add_one)) }
                            TextButton(onClick = {
                                edit(i)
                            }, enabled = !busy) { Text(stringResource(R.string.edit)) }
                        }
                    }
                }
            }
        }
        item { Column(verticalArrangement = Arrangement.spacedBy(14.dp)) { footer() } }
    }
}

@Composable
internal fun InterfaceLanguageMenu(onSelect: (UiLanguage) -> Unit) {
    val selected = UiLocalization.language(LocalContext.current)
    var expanded by remember { mutableStateOf(false) }
    Box {
        val description = stringResource(R.string.ui_language, stringResource(selected.label))
        TextButton(onClick = { expanded = true }, modifier = Modifier.semantics { contentDescription = description }) {
            Text(selected.tag.uppercase(Locale.ROOT))
        }
        DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            UiLanguage.entries.forEach { language ->
                DropdownMenuItem(
                    text = { Text(stringResource(language.label)) },
                    onClick = {
                        expanded = false
                        onSelect(language)
                    }
                )
            }
        }
    }
}

@Composable
internal fun TextPicker(
    title: String,
    selected: String,
    choices: List<Pair<String, String>>,
    enabled: Boolean = true,
    onPick: (String) -> Unit
) {
    var open by remember { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(title, style = MaterialTheme.typography.labelMedium)
        Box {
            OutlinedButton(onClick = { open = true }, enabled = enabled) {
                Text(choices.firstOrNull { it.first == selected }?.second ?: selected)
            }
            DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                choices.forEach { (key, label) ->
                    DropdownMenuItem(text = { Text(label) }, onClick = {
                        open = false
                        onPick(key)
                    })
                }
            }
        }
    }
}

@Composable
private fun ReviewScreen(
    s: ScannerScreen,
    review: Review,
    index: SetIndex,
    model: ScannerModel,
    repository: CollectionRepository
) {
    val old = review.edited?.let { s.draft.lines.getOrNull(it) }
    var input by rememberSaveable(review) { mutableStateOf("") }
    var language by rememberSaveable(review) { mutableStateOf(old?.language ?: s.draft.preferredLanguage) }
    var custom by rememberSaveable(review) { mutableStateOf("") }
    var finish by rememberSaveable(review) { mutableStateOf(old?.finish ?: "nonfoil") }
    val distinct = remember(index) { index.cards.map(Card::language).distinct().sorted() }
    val languages = distinct.map { it to languageLabel(it) } +
        listOfNotNull(s.draft.preferredLanguage.takeIf { it !in distinct }?.let { it to languageLabel(it) }) +
        listOf("@other" to stringResource(R.string.language_other))
    val candidates = remember(input, language, review, index) {
        if (input.isBlank()) review.candidates else Matcher.manual(index, input, language)
    }
    var selectedNumber by rememberSaveable(input, candidates) { mutableStateOf(candidates.singleOrNull()?.number) }
    val selection = candidates.firstOrNull { it.number == selectedNumber }
    val shown = selection?.let { Matcher.localized(index, it, if (language == "@other") custom else language, finish) }
    val enabled = !s.busy && shown != null && finish in shown.finishes
    PageHeader(stringResource(R.string.confirm_card), back = model::dismissReview)
    Column(
        Modifier.fillMaxSize().imePadding().verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Text(stringResource(R.string.confirmation_copy))
        if (old != null && s.draft.unavailable(old)) {
            s.draft.retired[old.printing]?.let {
                Text(stringResource(R.string.collector_name, it.number, it.displayName))
            }
            Text(stringResource(R.string.scan_printing_missing))
        }
        review.photo?.let { img ->
            Image(img.asImageBitmap(), stringResource(R.string.camera_preview), Modifier.height(175.dp).fillMaxWidth())
        }
        OutlinedTextField(
            input,
            { input = it },
            Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.manual_search)) },
            singleLine = true
        )
        if (candidates.isEmpty()) Text(stringResource(R.string.no_match), style = MaterialTheme.typography.bodySmall)
        if (candidates.isNotEmpty()) {
            Text(
                stringResource(R.string.choose_card),
                style = MaterialTheme.typography.labelLarge
            )
        }
        for (c in candidates.take(20)) {
            val selected = selection?.number == c.number
            Row(
                Modifier.fillMaxWidth().selectable(selected, role = Role.RadioButton) {
                    selectedNumber = c.number
                    if (finish !in c.finishes) finish = c.finishes.firstOrNull().orEmpty()
                }.padding(vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                RadioButton(selected = selected, onClick = null)
                Text(stringResource(R.string.collector_name, c.number, c.displayName))
            }
        }
        shown?.let { OwnedCopies(repository, index.code, it.number) }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            TextPicker(stringResource(R.string.language), language, languages) { language = it }
            TextPicker(
                stringResource(R.string.finish),
                finish,
                (shown?.finishes ?: listOf("nonfoil", "foil", "etched")).map { it to finishLabel(it) }
            ) { finish = it }
        }
        if (language == "@other") {
            OutlinedTextField(
                custom,
                { custom = it.take(64) },
                label = { Text(stringResource(R.string.language_code_label)) },
                singleLine = true
            )
        }
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(
                onClick = {
                    shown?.let {
                        model.confirm(
                            it,
                            if (language == "@other") {
                                custom
                            } else {
                                language
                            },
                            finish
                        )
                    }
                },
                enabled = enabled
            ) { Text(stringResource(R.string.add_to_batch)) }
            TextButton(onClick = model::dismissReview, enabled = !s.busy) { Text(stringResource(R.string.cancel)) }
        }
        s.notice?.let { Text(stringResource(it)) }
    }
}

@Composable
internal fun CameraScreen(mode: Shoot, onClose: () -> Unit, onError: (Int) -> Unit, onCapture: (Bitmap) -> Unit) {
    val context = LocalContext.current
    val life = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    val executor = remember(context) { ContextCompat.getMainExecutor(context) }
    val useCase = remember {
        val size = ResolutionStrategy(Size(2048, 1536), ResolutionStrategy.FALLBACK_RULE_CLOSEST_LOWER_THEN_HIGHER)
        ImageCapture.Builder()
            .setResolutionSelector(ResolutionSelector.Builder().setResolutionStrategy(size).build())
            .setCaptureMode(ImageCapture.CAPTURE_MODE_MINIMIZE_LATENCY)
            .build()
    }
    var ready by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    val view = remember(context) { PreviewView(context).also { it.scaleType = PreviewView.ScaleType.FIT_CENTER } }
    val cameraDescription = stringResource(R.string.camera_preview)
    DisposableEffect(life, view) {
        var disposed = false
        var provider: ProcessCameraProvider? = null
        val preview = Preview.Builder().build()
        val future = ProcessCameraProvider.getInstance(context)
        future.addListener({
            if (!disposed) {
                try {
                    provider = future.get()
                    preview.setSurfaceProvider(view.surfaceProvider)
                    provider?.bindToLifecycle(life, CameraSelector.DEFAULT_BACK_CAMERA, preview, useCase)
                    ready = true
                } catch (_: Exception) {
                    onError(R.string.camera_failed)
                }
            }
        }, executor)
        onDispose {
            disposed = true
            provider?.unbind(preview, useCase)
        }
    }
    val title = when (mode) {
        Shoot.CollectionPair -> R.string.collection_scan_code
        Shoot.Card -> R.string.scan
    }
    val help = when (mode) {
        Shoot.CollectionPair -> R.string.collection_camera_help
        Shoot.Card -> R.string.scan_help
    }
    Column(
        Modifier.fillMaxSize().systemBarsPadding().padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(11.dp)
    ) {
        Text(
            stringResource(title),
            style = MaterialTheme.typography.headlineMedium
        )
        Text(stringResource(help))
        AndroidView(
            factory = { view.apply { contentDescription = cameraDescription } },
            modifier = Modifier.weight(1f).fillMaxWidth()
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(enabled = ready && !busy, onClick = {
                busy = true
                useCase.takePicture(
                    executor,
                    object : ImageCapture.OnImageCapturedCallback() {
                        override fun onCaptureSuccess(image: ImageProxy) {
                            scope.processCapture(image, ImageProxy::uprightBitmap, onCapture) {
                                onError(R.string.capture_failed)
                            }
                        }
                        override fun onError(exception: ImageCaptureException) {
                            onError(R.string.capture_failed)
                        }
                    }
                )
            }) { Text(stringResource(if (mode == Shoot.Card) R.string.capture_card else R.string.capture_pair)) }
            TextButton(onClick = onClose, enabled = !busy) { Text(stringResource(R.string.cancel)) }
        }
    }
}

@Composable
internal fun finishLabel(value: String): String = when (value) {
    "nonfoil" -> stringResource(R.string.nonfoil)
    "foil" -> stringResource(R.string.foil)
    "etched" -> stringResource(R.string.etched)
    else -> value
}

@Composable
internal fun languageLabel(value: String): String {
    val label = when (value) {
        "en" -> R.string.lang_en
        "de" -> R.string.lang_de
        "ja" -> R.string.lang_ja
        "fr" -> R.string.lang_fr
        "es" -> R.string.lang_es
        "it" -> R.string.lang_it
        "pt" -> R.string.lang_pt
        "ko" -> R.string.lang_ko
        "ru" -> R.string.lang_ru
        "zhs" -> R.string.lang_zhs
        "zht" -> R.string.lang_zht
        "he" -> R.string.lang_he
        "la" -> R.string.lang_la
        "grc" -> R.string.lang_grc
        "ar" -> R.string.lang_ar
        "sa" -> R.string.lang_sa
        "ph" -> R.string.lang_ph
        "qya" -> R.string.lang_qya
        else -> return value
    }
    return stringResource(label)
}
