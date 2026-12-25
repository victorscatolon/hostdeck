const { items } = pm.response.json();
for (const { id, price } of items) pm.test(`item ${id} is cheap`, () => { pm.expect(price).to.be.below(20); });
