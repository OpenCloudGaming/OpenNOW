package com.opencloudgaming.opennow.xbox

import okhttp3.OkHttpClient
import java.util.concurrent.TimeUnit

internal val XboxHttp = OkHttpClient.Builder()
    .callTimeout(25, TimeUnit.SECONDS)
    .build()
