package com.opencloudgaming.opennow

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.google.android.gms.ads.AdSize
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class QueueBannerLayoutInstrumentedTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun portraitQueueStaysCenteredAsTheBannerAppearsAndDisappears() {
        verifyBannerLayout(viewportHeight = 480.dp, expectCentered = true)
    }

    @Test
    fun compactQueueKeepsControlsClearOfTheBanner() {
        verifyBannerLayout(viewportHeight = 260.dp, expectCentered = false)
    }

    private fun verifyBannerLayout(viewportHeight: Dp, expectCentered: Boolean) {
        val bannerEligible = mutableStateOf(false)
        val hasAd = mutableStateOf(false)
        val adSize = AdSize.BANNER
        compose.setContent {
            Box(Modifier.fillMaxWidth().height(viewportHeight).testTag("queue-viewport")) {
                QueueScreenLayout(banner = {
                    if (bannerEligible.value) {
                        QueueBannerSlot(adSize) {
                            if (hasAd.value) {
                                Box(Modifier.align(Alignment.Center).size(adSize.width.dp, adSize.height.dp)
                                    .testTag("queue-banner"))
                            }
                        }
                    }
                }) { footerHeight ->
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center.centerAboveQueueFooter(footerHeight)) {
                        Box(Modifier.size(200.dp).testTag("queue-controls"))
                    }
                }
            }
        }

        val viewport = compose.onNodeWithTag("queue-viewport").fetchSemanticsNode().boundsInRoot
        val controls = compose.onNodeWithTag("queue-controls")
        val beforeQueue = controls.fetchSemanticsNode().boundsInRoot
        assertEquals(viewport.center.y, beforeQueue.center.y, 1f)

        compose.runOnIdle { bannerEligible.value = true }
        val initialBounds = controls.fetchSemanticsNode().boundsInRoot
        if (expectCentered) {
            assertEquals(beforeQueue, initialBounds)
        } else {
            assertTrue(initialBounds.top >= viewport.top)
            assertTrue(initialBounds.center.y < viewport.center.y)
        }

        compose.runOnIdle { hasAd.value = true }
        val banner = compose.onNodeWithTag("queue-banner").assertIsDisplayed()
        assertEquals(initialBounds, controls.fetchSemanticsNode().boundsInRoot)
        assertTrue(banner.fetchSemanticsNode().boundsInRoot.top >= initialBounds.bottom)

        compose.runOnIdle { hasAd.value = false }
        banner.assertDoesNotExist()
        assertEquals(initialBounds, controls.fetchSemanticsNode().boundsInRoot)
    }
}
