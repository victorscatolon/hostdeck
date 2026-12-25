// `cheerio` 0.22 asks for a package that was never fixed; `package.json` puts the whole `lodash` in its place.
module.exports = require("lodash/pick");
