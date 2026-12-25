pm.test("path", () => { pm.response.to.have.jsonBody("address.zip"); });
pm.test("value", () => { pm.response.to.have.jsonBody("name", "Bia"); });
pm.test("whole", () => { pm.response.to.have.jsonBody(); });
