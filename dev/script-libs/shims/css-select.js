// `cheerio` 0.22 calls the module itself, as in `css-select` 1.x. The current version has names instead.
const { compile, selectAll } = require("css-select");

module.exports = (selector, elements, options) => selectAll(selector, elements, options);
module.exports.compile = (selector, options) => compile(selector, options);
