pm.environment.clear();
pm.globals.clear();
pm.test("empty", () => { pm.expect(pm.environment.toObject()).to.be.empty; pm.expect(pm.variables.get("shared")).to.equal("from collection"); });
