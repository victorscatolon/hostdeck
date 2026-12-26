package dev.portopus.app

import android.app.Application
import android.content.Context
import android.os.Build
import android.system.Os
import java.io.File

/** Prepares what the core reads when it starts, before any screen. */
class PortopusApp : Application() {
  override fun onCreate() {
    super.onCreate()
    // The folder of this device that the file panes open. Others may read it through a cable, so
    // nothing of the vault goes there.
    val shared = getExternalFilesDir(null) ?: filesDir
    Os.setenv("HOME", shared.path, true)
    Os.setenv("TMPDIR", cacheDir.path, true)
    Os.setenv("HOSTNAME", Build.MODEL, true)
    // Only what comes in the folder of the libraries may run as a program.
    val host = File(applicationInfo.nativeLibraryDir, "libportopus_script_host.so")
    Os.setenv("PORTOPUS_SCRIPT_HOST", host.path, true)
    Files.clean(this)
    System.loadLibrary("portopus_app")
    start(this)
  }

  companion object {
    @JvmStatic private external fun start(context: Context)
  }
}
