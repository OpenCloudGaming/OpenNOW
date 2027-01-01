package com.opencloudgaming.opennow.xbox.input

import android.os.Build
import android.os.CombinedVibration
import android.os.VibrationEffect
import android.view.InputDevice
import java.util.concurrent.Executors

class GamepadRumbleController {
    private val executor = Executors.newSingleThreadExecutor()

    @Synchronized
    fun handleVibration(frame: VibrationFrame) {
        if (!executor.isShutdown) executor.execute { runCatching { tryNativeAndroidRumble(frame) } }
    }

    @Synchronized
    fun close() {
        if (!executor.isShutdown) executor.execute { runCatching { cancelNativeRumble() } }
        executor.shutdown()
    }

    private fun tryNativeAndroidRumble(frame: VibrationFrame): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return false
        val deviceIds = InputDevice.getDeviceIds()
        for (id in deviceIds) {
            val dev = InputDevice.getDevice(id) ?: continue
            val isPad = (dev.sources and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
                (dev.sources and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
            if (!isPad) continue
            val vm = dev.vibratorManager
            val motorIds = vm.vibratorIds
            if (motorIds.isEmpty()) continue

            val duration = frame.durationMs.toLong().coerceIn(0L, 5000L)
            val leftAmp = ((frame.leftMotorPercent * 255) / 100).coerceIn(0, 255)
            val rightAmp = ((frame.rightMotorPercent * 255) / 100).coerceIn(0, 255)

            if (duration == 0L || (leftAmp == 0 && rightAmp == 0)) {
                vm.cancel()
                return true
            }

            val builder = CombinedVibration.startParallel()
            if (motorIds.size >= 2) {
                if (leftAmp > 0) builder.addVibrator(motorIds[0], VibrationEffect.createOneShot(duration, leftAmp))
                if (rightAmp > 0) builder.addVibrator(motorIds[1], VibrationEffect.createOneShot(duration, rightAmp))
            } else {
                val amp = maxOf(leftAmp, rightAmp)
                builder.addVibrator(motorIds[0], VibrationEffect.createOneShot(duration, amp))
            }
            vm.vibrate(builder.combine())
            return true
        }
        return false
    }

    private fun cancelNativeRumble() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return
        for (id in InputDevice.getDeviceIds()) {
            val dev = InputDevice.getDevice(id) ?: continue
            val vm = dev.vibratorManager
            if (vm.vibratorIds.isNotEmpty()) runCatching { vm.cancel() }
        }
    }
}
