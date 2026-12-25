// The generators are in Rust (`dynamic.rs`), shared with `{{$guid}}` in requests, in place of `faker`.
const native = require("hostdeck:native");

for (const name of native.dynamicNames()) {
  exports[name] = { description: "", generator: () => native.dynamic(name) };
}
