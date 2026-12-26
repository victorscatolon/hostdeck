// Builds the APK: `pnpm android [--debug] [--target aarch64,x86_64]`. See docs/development.md.
import { execFileSync } from "node:child_process"
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs"
import { homedir } from "node:os"
import { dirname, join } from "node:path"
import { fileURLToPath } from "node:url"
import { parseArgs } from "node:util"

const ABIS = { aarch64: "arm64-v8a", x86_64: "x86_64" }
/** Has to be the minSdkVersion of tauri.android.conf.json. */
const API = 26

const root = join(dirname(fileURLToPath(import.meta.url)), "..")
const app = join(root, "src-tauri/gen/android/app")
const { values } = parseArgs({
  options: {
    debug: { type: "boolean", default: false },
    target: { type: "string", default: "aarch64" },
    /** Another folder for what cargo makes, so that it runs beside another build. */
    "target-dir": { type: "string", default: process.env.CARGO_TARGET_DIR ?? join(root, "target") },
  },
})
const targets = values.target.split(",")

function fail(message) {
  console.error(message)
  process.exit(1)
}

const slashes = (path) => path.replaceAll("\\", "/")

function sdk() {
  const usual = { win32: "AppData/Local/Android/Sdk", darwin: "Library/Android/sdk", linux: "Android/Sdk" }[process.platform]
  const found = [process.env.ANDROID_HOME, join(homedir(), usual)].find((p) => p && existsSync(p))
  return found ?? fail("Android SDK not found: set ANDROID_HOME.")
}

function ndk(home) {
  if (process.env.NDK_HOME) return process.env.NDK_HOME
  const versions = existsSync(join(home, "ndk")) ? readdirSync(join(home, "ndk")) : []
  const last = versions.sort((a, b) => a.localeCompare(b, "en", { numeric: true })).at(-1)
  return last ? join(home, "ndk", last) : fail("Android NDK not found: install it in the SDK, or set NDK_HOME.")
}

/** Goes inside the WebView that wry generates: the keyboard of a terminal must not correct what is typed. */
const WEBVIEW = `
    override fun onCreateInputConnection(attributes: android.view.inputmethod.EditorInfo): android.view.inputmethod.InputConnection? {
        val connection = super.onCreateInputConnection(attributes)
        Keyboard.adapt(attributes)
        return connection
    }
`

/** What cargo, the C crates and bindgen need to build for Android. */
function environment() {
  const home = sdk()
  const kit = ndk(home)
  const prebuilt = join(kit, "toolchains/llvm/prebuilt")
  const tools = join(prebuilt, readdirSync(prebuilt)[0])
  const exe = process.platform === "win32" ? ".exe" : ""
  const cmd = process.platform === "win32" ? ".cmd" : ""
  const clang = join(tools, "lib/clang")
  const headers = join(clang, readdirSync(clang)[0], "include")
  const env = { ...process.env, ANDROID_HOME: home, NDK_HOME: kit, ANDROID_NDK_HOME: kit, CARGO_TARGET_DIR: values["target-dir"], WRY_RUSTWEBVIEW_CLASS_EXTENSION: WEBVIEW }
  for (const target of targets) {
    const triple = `${target}-linux-android`
    const name = triple.replaceAll("-", "_")
    env[`CC_${name}`] = join(tools, `bin/clang${exe}`)
    env[`CXX_${name}`] = join(tools, `bin/clang++${exe}`)
    env[`AR_${name}`] = join(tools, `bin/llvm-ar${exe}`)
    env[`CFLAGS_${name}`] = env[`CXXFLAGS_${name}`] = `--target=${triple}${API}`
    env[`CARGO_TARGET_${name.toUpperCase()}_LINKER`] = join(tools, `bin/${triple}${API}-clang${cmd}`)
    // Only the compiler headers of the NDK: a libclang from elsewhere has none, or its own, and two sets cancel each other.
    env[`BINDGEN_EXTRA_CLANG_ARGS_${name}`] = `--target=${triple}${API} --sysroot=${slashes(join(tools, "sysroot"))} -nobuiltininc -isystem ${slashes(headers)}`
  }
  return env
}

const env = environment()
const run = (program, args) => execFileSync(program, args, { cwd: root, env, stdio: "inherit" })

for (const target of targets) if (!(target in ABIS)) fail(`Unknown target: ${target}. Use ${Object.keys(ABIS).join(" or ")}.`)

// The scripts of the API client run in a process of their own, and Android only runs what came as a library.
const jni = join(app, "src/main/jniLibs")
for (const abi of Object.values(ABIS)) rmSync(join(jni, abi), { recursive: true, force: true })
for (const target of targets) {
  const triple = `${target}-linux-android`
  const profile = values.debug ? [] : ["--release"]
  run("cargo", ["build", "--locked", "-p", "portopus-script", "--bin", "portopus-script-host", "--target", triple, ...profile])
  const folder = join(jni, ABIS[target])
  mkdirSync(folder, { recursive: true })
  const built = join(values["target-dir"], triple, values.debug ? "debug" : "release", "portopus-script-host")
  copyFileSync(built, join(folder, "libportopus_script_host.so"))
}

const tauri = join(root, "node_modules/@tauri-apps/cli/tauri.js")
const profile = values.debug ? ["--debug"] : []
run(process.execPath, [tauri, "android", "build", "--ci", "--apk", "--target", ...targets, ...profile])
const kind = values.debug ? "debug" : "release"

// From Android 15 on, a phone may have memory pages of 16 KB, and does not load a library aligned for 4.
const readelf = join(env.NDK_HOME, "toolchains/llvm/prebuilt")
const reader = join(readelf, readdirSync(readelf)[0], "bin", process.platform === "win32" ? "llvm-readelf.exe" : "llvm-readelf")
for (const target of targets)
  for (const name of ["libportopus_app.so", "libportopus_script_host.so"]) {
    const headers = execFileSync(reader, ["-lW", join(jni, ABIS[target], name)], { encoding: "utf8" })
    const loads = headers.split("\n").filter((l) => l.trim().startsWith("LOAD"))
    if (!loads.length || loads.some((l) => Number(l.trim().split(/\s+/).at(-1)) < 0x4000)) fail(`${name} (${target}) is not aligned for pages of 16 KB.`)
  }

const { version } = JSON.parse(readFileSync(join(root, "package.json"), "utf8"))
const out = join(root, "target/android")
rmSync(out, { recursive: true, force: true })
mkdirSync(out, { recursive: true })
const apk = join(out, `Portopus_${version}_${targets.map((t) => ({ aarch64: "arm64", x86_64: "x64" })[t]).join("-")}${values.debug ? "-debug" : ""}.apk`)
copyFileSync(join(app, `build/outputs/apk/universal/${kind}/app-universal-${kind}.apk`), apk)
console.log(`\nAPK: ${apk}`)
