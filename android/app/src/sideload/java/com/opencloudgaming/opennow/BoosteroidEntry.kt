package com.opencloudgaming.opennow

import android.app.Application
import com.opencloudgaming.opennow.boosteroid.BoosteroidController
import kotlinx.coroutines.CoroutineScope

internal const val BOOSTEROID_AVAILABLE = true

internal fun createBoosteroidPartner(
    application: Application,
    scope: CoroutineScope,
    record: PartnerDiagnosticSink,
): PartnerIntegration? = BoosteroidController(application, scope, PartnerDiagnostics(BOOSTEROID_PROVIDER_CODE, record))
