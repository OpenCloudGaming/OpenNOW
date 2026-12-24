package com.opencloudgaming.opennow

import android.content.Context
import android.content.ContextWrapper
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SupportNoticeInstrumentedTest {
    @Test
    fun announcementOnlyAppearsForUpgradesUntilDismissed() {
        val context = object : ContextWrapper(InstrumentationRegistry.getInstrumentation().targetContext) {
            override fun getSharedPreferences(name: String, mode: Int) =
                super.getSharedPreferences("support-test-$name", mode)
        }
        val storage = context.getSharedPreferences(APP_MONETIZATION_PREFS_NAME, Context.MODE_PRIVATE)
        fun load(updated: Boolean) = AppMonetizationPreferences(context).apply {
            initializeSupportNotice { updated }
        }
        try {
            storage.edit().clear().commit()
            assertTrue(load(updated = false).supportNoticeDismissed)
            assertTrue(load(updated = true).supportNoticeDismissed)

            storage.edit().clear().commit()
            assertFalse(load(updated = true).supportNoticeDismissed)
            load(updated = true).dismissSupportNotice()
            assertTrue(load(updated = true).supportNoticeDismissed)
        } finally {
            storage.edit().clear().commit()
        }
    }
}
