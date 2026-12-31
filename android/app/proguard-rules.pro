# Keep kotlinx.serialization generated serializers and companions
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt
-keepclassmembers class kotlinx.serialization.json.** {
    *** Companion;
}
-keepclasseswithmembers class kotlinx.serialization.json.** {
    kotlinx.serialization.KSerializer serializer(...);
}
-keep,includedescriptorclasses class com.takitanilabs.battlecruiser.proto.**$$serializer { *; }
-keepclassmembers class com.takitanilabs.battlecruiser.proto.** {
    *** Companion;
}
-keep,includedescriptorclasses class com.takitanilabs.battlecruiser.data.**$$serializer { *; }
-keepclassmembers class com.takitanilabs.battlecruiser.data.** {
    *** Companion;
}

# OkHttp optional platform integrations
-dontwarn org.bouncycastle.**
-dontwarn org.conscrypt.**
-dontwarn org.openjsse.**
-dontwarn java.lang.invoke.**
