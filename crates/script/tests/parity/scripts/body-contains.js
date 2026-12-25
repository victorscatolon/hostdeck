pm.test("Body is correct", function () { pm.response.to.have.body("response_body_string"); });
pm.test("Body matches string", function () { pm.expect(pm.response.text()).to.include("Ana"); });
