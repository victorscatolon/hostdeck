const schema = { type: "object", required: ["id", "email"], properties: { id: { type: "string" }, tags: { type: "array", items: { type: "string" } } } };
pm.test("Schema is valid", () => { pm.response.to.have.jsonSchema(schema); });
pm.test("one", () => { pm.expect(pm.response.json()).to.have.jsonSchema({ properties: { age: { type: "number", maximum: 5 } } }); });
