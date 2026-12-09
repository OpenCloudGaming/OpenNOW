-keep class org.webrtc.** { *; }
-keep class !org.jni_zero.JniZero,org.jni_zero.** { *; }
# WebRTC M150 omits the generated binding for the unused setJniClassLoader API.
# Keep the native entry points while allowing R8 to remove the unused method.
-keep class org.jni_zero.JniZero {
    @org.jni_zero.CalledByNative <methods>;
}
-keep class kotlinx.serialization.** { *; }
-keep class com.google.mlkit.common.internal.CommonComponentRegistrar { *; }
-keep class com.google.mlkit.common.sdkinternal.SharedPrefManager { *; }
-keepclassmembers class com.opencloudgaming.opennow.** {
    @kotlinx.serialization.Serializable *;
}
