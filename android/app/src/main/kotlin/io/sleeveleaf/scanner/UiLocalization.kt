package io.sleeveleaf.scanner

import android.app.LocaleManager
import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.os.LocaleList
import java.util.Locale

internal object UiLocalization {
    // Default resource text and its plural rules must use the same locale.
    // The device locale is not a request to change Sleeveleaf's language.
    fun localizedContext(base: Context): Context {
        val requested = if (Build.VERSION.SDK_INT >= 33) {
            base.getSystemService(LocaleManager::class.java)?.applicationLocales?.get(0)
        } else {
            null
        }
        val primary = requested ?: Locale.ENGLISH
        val locales = if (primary.language == "en") {
            LocaleList(primary)
        } else {
            LocaleList(primary, Locale.ENGLISH)
        }
        val configuration = Configuration(base.resources.configuration).apply {
            setLocales(locales)
            setLayoutDirection(primary)
        }
        return base.createConfigurationContext(configuration)
    }
}
