pm.test("Status code is 200", function () { pm.response.to.have.status(200); });
pm.test("Successful POST request", () => { pm.expect(pm.response.code).to.be.oneOf([201, 202]); });
pm.test("Status code name has string", () => { pm.response.to.have.status("Created"); });
