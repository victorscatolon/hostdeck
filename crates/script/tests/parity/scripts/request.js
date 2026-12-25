// ---- pre-request ----
pm.request.headers.add({ key: "X-Foo", value: "added" });
pm.request.url.query.add({ key: "extra", value: "1" });
console.log(pm.request.method, pm.request.url.getPath());
// ---- test ----
pm.test("sent", () => { const { foo, path } = pm.response.json().request; pm.expect(foo).to.equal("added"); pm.expect(path).to.equal("/echo?x=1&extra=1"); });
pm.test("request", () => { pm.expect(pm.request.method).to.equal("POST"); pm.expect(pm.request.headers.get("X-Foo")).to.equal("added"); pm.expect(pm.request.url.query.get("extra")).to.equal("1"); pm.expect(pm.request.url.getQueryString()).to.equal("x=1&extra=1"); });
