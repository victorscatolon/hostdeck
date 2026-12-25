const Ajv = require("ajv"), ajv = new Ajv({ logger: console, allErrors: true });
const valid = ajv.validate({ properties: { alpha: { type: "boolean" }, n: { minimum: 5 } } }, { alpha: 123, n: 1 });
pm.test("Schema is valid", () => { pm.expect(valid, JSON.stringify(ajv.errors)).to.be.true; });
