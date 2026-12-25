// Postman has `csv-parse` 1.x, whose `lib/sync` no longer exists. The current version splits the text, and the records
// are put together here with the options and the rules of 1.x.
const { parse } = require("csv-parse/sync");

const INTEGER = /^[-+]?[1-9]+[0-9]*$/;

function autoParse(value, dates) {
  if (INTEGER.test(value)) return parseInt(value, 10);
  if (value - parseFloat(value) + 1 >= 0) return parseFloat(value);
  const date = dates ? Date.parse(value) : NaN;
  return Number.isNaN(date) ? value : new Date(date);
}

module.exports = (data, options) => {
  const o = options ?? {};
  const lines = parse(data, {
    bom: true,
    comment: o.comment,
    delimiter: o.delimiter ?? ",",
    escape: o.escape ?? '"',
    info: true,
    ltrim: Boolean(o.trim || o.ltrim),
    quote: o.quote === undefined ? '"' : o.quote || false,
    raw: Boolean(o.raw),
    record_delimiter: o.rowDelimiter ?? [],
    relax_column_count: true,
    relax_quotes: Boolean(o.relax),
    rtrim: Boolean(o.trim || o.rtrim),
    skip_empty_lines: Boolean(o.skip_empty_lines),
  });

  let columns = o.columns ?? null;
  let width = 0;
  let count = 0;
  const rows = [];
  for (const { record, raw, info } of lines) {
    const line = o.auto_parse ? record.map((v) => autoParse(v, o.auto_parse_date)) : record;
    if (o.skip_lines_with_empty_values && line.join("").trim() === "") continue;
    if (columns === true || typeof columns === "function") {
      columns = columns === true ? line : columns(line);
      continue;
    }
    width ||= columns ? columns.length : line.length;
    // An empty line is a record, but it does not count and may have fewer columns.
    if (line.length !== 1 || line[0] !== "") {
      if (line.length !== width && !o.relax_column_count) {
        throw new Error(
          columns
            ? `Number of columns on line ${info.lines} does not match header`
            : `Number of columns is inconsistent on line ${info.lines}`,
        );
      }
      count++;
    }
    if (count < o.from || count > o.to) continue;
    // `fromEntries` makes a column called `__proto__` an ordinary one.
    let row = columns ? Object.fromEntries(line.map((v, i) => [columns[i], v]).filter((_, i) => columns[i] !== false)) : line;
    if (o.objname) row = [columns ? row[o.objname] : row[0], columns ? row : row[1]];
    rows.push(o.raw ? { raw, row } : row);
  }
  return o.objname ? Object.fromEntries(rows) : rows;
};
