// ---- pre-request ----
pm.request.body.update({ mode: "urlencoded", urlencoded: [{ key: "a", value: "b" }] });
pm.request.headers.upsert({ key: "Content-Type", value: "application/x-www-form-urlencoded" });
// ---- test ----
pm.test("body", () => { pm.expect(pm.response.json().request.body).to.equal("a=b"); });
