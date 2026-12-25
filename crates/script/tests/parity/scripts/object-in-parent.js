pm.test("Object is contained", () => {
  const expectedObject = { created: true, errors: [] };
  pm.expect(pm.response.json().result).to.deep.include(expectedObject);
});
pm.test("deep fail", () => { pm.expect({ a: 1, b: { c: [1, 2] } }).to.eql({ a: 1, b: { c: [1, 3] } }); });
