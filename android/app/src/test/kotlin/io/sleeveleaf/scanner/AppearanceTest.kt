package io.sleeveleaf.scanner

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AppearanceTest {
    @Test fun onlySystemThemeTracksTheDevice() {
        val default = Appearance().theme
        assertTrue(default.isDark(systemDark = true))
        assertFalse(default.isDark(systemDark = false))
        for (systemDark in listOf(false, true)) {
            assertTrue(ThemeMode.Dark.isDark(systemDark))
            assertFalse(ThemeMode.Light.isDark(systemDark))
        }
    }
}
