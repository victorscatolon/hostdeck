pm.test("size", () => { pm.expect(pm.response.responseSize).to.equal(pm.response.text().length); pm.expect(pm.response.size().body).to.equal(pm.response.responseSize); });
pm.test("time", () => { pm.expect(pm.response.responseTime).to.be.below(20000); });
