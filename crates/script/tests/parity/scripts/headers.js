pm.test("Content-Type header is present", () => { pm.response.to.have.header("Content-Type"); });
pm.test("Content-Type header is application/json", () => { pm.expect(pm.response.headers.get("Content-Type")).to.include("application/json"); });
pm.test("value", () => { pm.response.to.have.header("X-Request-Id", "wrong"); });
pm.test("absent", () => { pm.response.to.not.have.header("X-Request-Id"); });
