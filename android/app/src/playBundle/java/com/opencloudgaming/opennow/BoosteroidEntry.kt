package com.opencloudgaming.opennow

import android.app.Application
import kotlinx.coroutines.CoroutineScope

internal const val BOOSTEROID_AVAILABLE = false

@Suppress("UNUSED_PARAMETER")
internal fun createBoosteroidPartner(
    application: Application,
    scope: CoroutineScope,
    record: PartnerDiagnosticSink,
): PartnerIntegration? = null
