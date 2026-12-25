const { tags, items } = pm.response.json();
pm.test("areas", () => { pm.expect(tags).to.include("a"); pm.expect(tags).to.have.members(["b", "a"]); pm.expect(tags).to.have.lengthOf(2); });
pm.test("find", () => { const item = items.find((i) => i.id === 2); pm.expect(item, "item").to.be.an("object", "Could not find the setting"); pm.expect(item.price).to.be.above(10); });
pm.test("members fail", () => { pm.expect(tags).to.have.members(["c"]); });
