// ---- pre-request ----
pm.globals.set("where", "global");
pm.collectionVariables.set("where", "collection");
pm.variables.set("only", "local");
// ---- test ----
pm.test("precedence", () => { pm.expect(pm.variables.get("where")).to.equal("collection"); pm.expect(pm.variables.get("shared")).to.equal("from environment"); });
pm.environment.set("where", "environment");
pm.test("now", () => { pm.expect(pm.variables.get("where")).to.equal("environment"); });
pm.variables.set("where", "local");
pm.test("local", () => { pm.expect(pm.variables.get("where")).to.equal("local"); pm.expect(pm.globals.get("where")).to.equal("global"); });
pm.test("only", () => { pm.expect(pm.variables.get("only")).to.equal("local"); });
