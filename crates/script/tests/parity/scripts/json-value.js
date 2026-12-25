pm.test("Person is Ana", () => {
  const responseJson = pm.response.json();
  pm.expect(responseJson.name).to.eql("Ana");
  pm.expect(responseJson.age).to.eql(23);
});
pm.test("nested", () => { const { address } = pm.response.json(); pm.expect(address).to.have.property("city", "Lisbon"); });
