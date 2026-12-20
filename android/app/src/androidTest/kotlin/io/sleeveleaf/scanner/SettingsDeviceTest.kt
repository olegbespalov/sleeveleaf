package io.sleeveleaf.scanner

import android.content.Context
import androidx.compose.ui.test.assertHasClickAction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import java.text.NumberFormat
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class SettingsDeviceTest {
    @get:Rule val ui = createAndroidComposeRule<MainActivity>()

    private fun openSettings() {
        val menu = ui.activity.getString(R.string.nav_more)
        val settings = ui.activity.getString(R.string.settings_title)
        ui.waitUntil(10_000) {
            ui.onAllNodes(
                hasContentDescription(menu) or hasContentDescription(settings)
            ).fetchSemanticsNodes().isNotEmpty()
        }
        if (ui.onAllNodes(hasContentDescription(menu)).fetchSemanticsNodes().isNotEmpty()) {
            ui.onNodeWithContentDescription(menu).performClick()
            ui.onNodeWithText(settings).performClick()
        } else {
            ui.onNodeWithContentDescription(settings).performClick()
        }
    }

    @Test fun aboutShowsInstalledVersionAndOpensBothOfflineLicenses() {
        fun label(id: Int) = ui.activity.getString(id)
        fun tap(id: Int) = ui.onNodeWithText(label(id)).performScrollTo().performClick()
        fun checkLicense(button: Int, title: String) {
            tap(button)
            ui.waitUntil(5_000) {
                ui.onAllNodesWithText(title, substring = true).fetchSemanticsNodes().isNotEmpty()
            }
            ui.onNodeWithText(title, substring = true).assertIsDisplayed()
            ui.onNodeWithContentDescription(label(R.string.about_back)).performClick()
        }

        openSettings()
        tap(R.string.about_title)
        ui.onNodeWithText(ui.activity.getString(R.string.about_version, BuildConfig.VERSION_NAME)).assertIsDisplayed()
        ui.onNodeWithText(label(R.string.about_github)).assertHasClickAction()
        ui.onNodeWithText(label(R.string.about_fan_notice)).performScrollTo().assertIsDisplayed()
        checkLicense(R.string.about_app_license, "GNU GENERAL PUBLIC LICENSE")
        checkLicense(R.string.about_scanner_license, "Version 2.0, January 2004")
        ui.onNodeWithContentDescription(label(R.string.about_back)).performClick()
        ui.onNodeWithText(label(R.string.about_title)).assertHasClickAction()
    }

    @Test fun themeAndTextSizeSurviveReopeningSettings() {
        val preferences = ui.activity.getSharedPreferences("appearance", Context.MODE_PRIVATE)
        val before = Appearance.load(preferences)
        val theme = if (before.theme == ThemeMode.Dark) ThemeMode.Light else ThemeMode.Dark
        val increase = before.percent < Appearance.sizes.last
        val resize = if (increase) R.string.settings_larger else R.string.settings_smaller
        val percent = before.percent + if (increase) 10 else -10
        val format = NumberFormat.getPercentInstance(ui.activity.resources.configuration.locales[0])
        fun label(id: Int) = ui.activity.getString(id)
        fun open() = openSettings()
        try {
            open()
            ui.onNodeWithText(label(theme.label)).performClick()
            val heading = ui.onNodeWithText(label(R.string.settings_theme))
            val originalHeight = heading.fetchSemanticsNode().size.height
            ui.onNodeWithContentDescription(label(resize)).performScrollTo().performClick()
            val resizedHeight = heading.fetchSemanticsNode().size.height
            assertTrue(if (increase) resizedHeight > originalHeight else resizedHeight < originalHeight)
            ui.onNodeWithText(label(R.string.settings_done)).performScrollTo().performClick()
            ui.activityRule.scenario.recreate()
            open()
            ui.onNodeWithText(label(theme.label)).assertIsSelected()
            ui.onNodeWithText(format.format(percent / 100.0)).assertExists()
        } finally {
            before.save(preferences)
        }
    }
}
