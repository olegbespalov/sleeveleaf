package io.sleeveleaf.scanner

import android.content.SharedPreferences
import androidx.annotation.StringRes
import androidx.compose.material3.Typography
import androidx.compose.ui.text.TextStyle
import androidx.core.content.edit

internal enum class ThemeMode(val key: String, @param:StringRes val label: Int) {
    System("system", R.string.theme_system),
    Light("light", R.string.theme_light),
    Dark("dark", R.string.theme_dark);

    fun isDark(systemDark: Boolean) = when (this) {
        System -> systemDark
        Light -> false
        Dark -> true
    }
}

internal data class Appearance(val theme: ThemeMode = ThemeMode.System, val percent: Int = 100) {
    fun save(preferences: SharedPreferences) {
        preferences.edit {
            putString("theme", theme.key)
            putInt("text_percent", percent)
        }
    }

    companion object {
        val sizes = 80..140 step 10

        fun load(preferences: SharedPreferences): Appearance {
            val key = preferences.getString("theme", null)
            return Appearance(
                ThemeMode.entries.firstOrNull { it.key == key } ?: ThemeMode.System,
                preferences.getInt("text_percent", 100).takeIf { it in sizes } ?: 100
            )
        }
    }
}

// Dialogs and bottom sheets provide their own density but inherit the app typography.
internal fun Typography.scaled(percent: Int): Typography {
    if (percent == 100) return this
    val scale = percent / 100f
    fun TextStyle.resize() = copy(fontSize = fontSize * scale, lineHeight = lineHeight * scale)
    return copy(
        displayLarge = displayLarge.resize(),
        displayMedium = displayMedium.resize(),
        displaySmall = displaySmall.resize(),
        headlineLarge = headlineLarge.resize(),
        headlineMedium = headlineMedium.resize(),
        headlineSmall = headlineSmall.resize(),
        titleLarge = titleLarge.resize(),
        titleMedium = titleMedium.resize(),
        titleSmall = titleSmall.resize(),
        bodyLarge = bodyLarge.resize(),
        bodyMedium = bodyMedium.resize(),
        bodySmall = bodySmall.resize(),
        labelLarge = labelLarge.resize(),
        labelMedium = labelMedium.resize(),
        labelSmall = labelSmall.resize()
    )
}
