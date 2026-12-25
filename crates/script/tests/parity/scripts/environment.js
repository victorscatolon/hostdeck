pm.environment.set("token", "abc123");
pm.environment.set("count", 5);
pm.environment.set("flag", true);
pm.environment.unset("old");
pm.test("get", () => { pm.expect(pm.environment.get("token")).to.equal("abc123"); pm.expect(pm.environment.get("count")).to.equal(5); pm.expect(pm.environment.get("nope")).to.equal(undefined); });
pm.test("has", () => { pm.expect(pm.environment.has("old")).to.be.false; pm.expect(pm.environment.has("stage")).to.be.true; });
pm.test("name", () => { pm.expect(pm.environment.name).to.equal("Local"); });
