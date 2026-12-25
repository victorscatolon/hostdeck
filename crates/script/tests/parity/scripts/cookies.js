pm.test("cookie", () => { pm.expect(pm.cookies.has("session")).to.be.true; pm.expect(pm.cookies.get("session")).to.equal("xyz"); pm.expect(pm.cookies.toObject()).to.eql({ session: "xyz" }); });
pm.test("missing", () => { pm.expect(pm.cookies.has("no")).to.be.true; });
