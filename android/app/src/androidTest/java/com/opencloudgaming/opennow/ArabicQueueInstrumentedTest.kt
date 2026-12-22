package com.opencloudgaming.opennow

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.LayoutDirection
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class ArabicQueueInstrumentedTest {
    @get:Rule val compose = createComposeRule()

    @Test fun rtlCountdownKeepsTensLeftOfUnitsAndLabelOnRight() {
        val digits = mutableStateOf("92")
        val prefix = "ترتيبك في قائمة الانتظار: "
        compose.setContent {
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Rtl) {
                AnimatedQueueStatusText(prefix + digits.value, digits.value.toInt(), compact = true)
            }
        }
        for (number in listOf("92", "89", "87", "٨٦")) {
            compose.runOnIdle { digits.value = number }
            // In 92 → 89 the outgoing 9 remains in the first slot. The incoming 9 is drawn last.
            fun left(digit: Char) = compose.onAllNodesWithText(digit.toString(), useUnmergedTree = true)
                .fetchSemanticsNodes().last().boundsInRoot.left
            val label = compose.onNodeWithText(prefix).fetchSemanticsNode().boundsInRoot
            assertTrue(number, left(number[0]) < left(number[1]))
            assertTrue(number, left(number[1]) < label.left)
        }
    }
}
