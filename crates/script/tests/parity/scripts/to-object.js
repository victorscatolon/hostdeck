pm.collectionVariables.set("extra", "1");
pm.test("objects", () => { pm.expect(pm.collectionVariables.toObject()).to.eql({ shared: "from collection", api: "v1", extra: "1" }); });
pm.test("all", () => { const all = pm.variables.toObject(); pm.expect(all.shared).to.equal("from environment"); pm.expect(all.api).to.equal("v1"); });
