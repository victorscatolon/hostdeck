// ---- pre-request ----
const body = JSON.parse(pm.request.body.raw);
body.stamp = 1;
pm.request.body.raw = JSON.stringify(body);
// ---- test ----
pm.test("body", () => { pm.expect(JSON.parse(pm.response.json().request.body)).to.eql({ hello: "world", stamp: 1 }); });
