package io.sleeveleaf.scanner

import android.app.LocaleManager
import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.os.LocaleList
import androidx.annotation.StringRes
import androidx.core.content.edit
import java.util.Locale

internal enum class UiLanguage(val tag: String, @param:StringRes val label: Int) {
    English("en", R.string.ui_lang_en),
    German("de", R.string.ui_lang_de),
    Russian("ru", R.string.ui_lang_ru)
}

internal object UiLocalization {
    private const val PREFERENCES = "interface"
    private const val LANGUAGE = "language"

    fun language(context: Context): UiLanguage {
        val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            context.getSystemService(LocaleManager::class.java)?.applicationLocales?.get(0)?.language
        } else {
            context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).getString(LANGUAGE, null)
        }
        return UiLanguage.entries.firstOrNull { it.tag == code } ?: UiLanguage.English
    }

    fun select(activity: MainActivity, selected: UiLanguage) {
        if (language(activity) == selected) return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            // The platform persists the preference and recreates the activity.
            activity.getSystemService(LocaleManager::class.java)?.applicationLocales =
                LocaleList.forLanguageTags(selected.tag)
        } else {
            activity.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).edit {
                putString(LANGUAGE, selected.tag)
            }
            activity.recreate()
        }
    }

    // Default resource text and its plural rules must use the same locale.
    // The device locale is not a request to change Sleeveleaf's language.
    fun localizedContext(base: Context, selected: UiLanguage = language(base)): Context {
        val primary = Locale.forLanguageTag(selected.tag)
        val configuration = Configuration(base.resources.configuration).apply {
            // A single locale makes the first-launch English default independent of the device.
            setLocales(LocaleList(primary))
            setLayoutDirection(primary)
        }
        return base.createConfigurationContext(configuration)
    }
}
