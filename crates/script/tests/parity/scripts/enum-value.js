pm.test("Value is in valid list", () => { pm.expect(pm.response.json().type).to.be.oneOf(["Subscriber", "Customer", "User"]); });
pm.test("Value is not", () => { pm.expect(pm.response.json().type).to.be.oneOf(["Admin"]); });
