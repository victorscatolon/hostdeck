// `iconv-lite` carries tables that the native side already has.
const native = require("hostdeck:native");

exports.encodingExists = (name) => native.charsetExists(String(name));
exports.decode = (bytes, name) => native.decode(bytes, String(name), false, false);
