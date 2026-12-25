pm.test("async test", function (done) { setTimeout(() => { pm.expect(pm.response.code).to.equal(201); done(); }, 50); });
pm.test("async fails", function (done) { setTimeout(() => { done(new Error("late failure")); }, 10); });
