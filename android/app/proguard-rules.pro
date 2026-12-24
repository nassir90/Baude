# What R8, Android's build optimiser, leaves as it is in the release build.

# Telemetry names an error by its class, file and function, and shows its lines (PhoneErrors): names kept, and Baude's
# own functions never merged into one another. (Voice's page calls its Bridge by name too.)
-dontobfuscate
-keepattributes SourceFile,LineNumberTable
-keep class dev.baude.android.** { *; }

# The ssh library finds each of its algorithms by its class's name.
-keep class com.jcraft.jsch.** { *; }
# (what it can use on a desktop and isn't in the app: other crypto, Kerberos, Pageant, unix sockets, loggers)
-dontwarn org.bouncycastle.**
-dontwarn org.ietf.jgss.**
-dontwarn com.sun.jna.**
-dontwarn org.newsclub.net.unix.**
-dontwarn org.apache.logging.log4j.**
-dontwarn org.slf4j.**
