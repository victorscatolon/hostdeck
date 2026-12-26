# Called by the Rust side, by name.
-keepclasseswithmembernames,includedescriptorclasses class * { native <methods>; }
-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }
-keep class dev.portopus.app.DevicePlugin { *; }
-keep @app.tauri.annotation.InvokeArg class dev.portopus.app.** { *; }
