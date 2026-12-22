package com.opencloudgaming.opennow

import android.app.Application
import com.opencloudgaming.opennow.boosteroid.BoosteroidController
import kotlinx.coroutines.CoroutineScope

internal const val BOOSTEROID_AVAILABLE = true

internal fun createPartners(
    application: Application,
    scope: CoroutineScope,
    record: PartnerDiagnosticSink,
): List<PartnerIntegration> =
    listOf(
        BoosteroidController(application, scope, PartnerDiagnostics(BOOSTEROID_PROVIDER_CODE, record)),
        com.opencloudgaming.opennow.xbox.XboxController(application, scope, PartnerDiagnostics(XBOX_PROVIDER_CODE, record)),
    )
