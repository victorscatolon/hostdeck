const schema = { items: { type: "boolean" } };
pm.test("Schema is valid", function () { pm.expect(tv4.validate([true, false], schema)).to.be.true; pm.expect(tv4.validate([true, 123], schema)).to.be.true; });
