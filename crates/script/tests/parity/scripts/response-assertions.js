pm.test("ok", () => { pm.response.to.be.ok; pm.response.to.be.withBody; pm.response.to.be.json; });
pm.test("classes", () => { pm.response.to.be.success; pm.response.to.not.be.error; });
pm.test("not found", () => { pm.response.to.be.notFound; });
pm.test("server error", () => { pm.response.to.be.serverError; });
pm.test("rate", () => { pm.response.to.be.rateLimited; });
