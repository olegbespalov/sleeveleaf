package io.sleeveleaf.scanner

import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.activity.compose.setContent
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.SdkSuppress
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class PairingCodeUiTest {
    @get:Rule val ui = createAndroidComposeRule<MainActivity>()

    @SdkSuppress(minSdkVersion = 29)
    @Test
    fun secretIsMaskedInASecureDialogAndSubmittedIntact() {
        var received = ""
        ui.runOnUiThread {
            ui.activity.setContent {
                MaterialTheme {
                    PairingCodeDialog(2048, {}) { received = it }
                }
            }
        }
        val field = ui.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.Password))
        field.performTextInput("test-code")
        val displayed = field.fetchSemanticsNode().config[SemanticsProperties.EditableText].text
        assertTrue(displayed.isNotEmpty() && displayed.all { it == '•' })
        ui.runOnIdle {
            val secure = WindowManager.LayoutParams.FLAG_SECURE
            assertEquals(0, ui.activity.window.attributes.flags and secure)
            assertTrue(
                WindowInspector.getGlobalWindowViews().any {
                    val params = it.layoutParams as? WindowManager.LayoutParams
                    params != null && params.flags and secure != 0
                }
            )
        }
        ui.onNodeWithText(ui.activity.getString(R.string.connect)).performClick()
        assertEquals("test-code", received)
    }
}
