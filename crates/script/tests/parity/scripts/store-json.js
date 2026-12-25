pm.environment.set("user", JSON.stringify(pm.response.json().address));
pm.test("back", () => { pm.expect(JSON.parse(pm.environment.get("user")).city).to.equal("Lisbon"); });
const { items } = pm.response.json();
items.forEach((item, i) => pm.collectionVariables.set(`item_${i}`, item.id));
