package com.opencloudgaming.opennow

import android.app.Application
import com.opencloudgaming.opennow.boosteroid.BoosteroidController
import kotlinx.coroutines.CoroutineScope

internal const val BOOSTEROID_AVAILABLE = true

internal fun createPartners(application: Application, scope: CoroutineScope): List<PartnerIntegration> =
    listOf(BoosteroidController(application, scope), com.opencloudgaming.opennow.xbox.XboxController(application, scope))
