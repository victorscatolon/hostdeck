pm.sendRequest({ url: pm.environment.get("base") + "/post", method: "POST", header: "X-Foo: text", body: { mode: "urlencoded", urlencoded: [{ key: "a", value: "1" }, { key: "b", value: "two words" }] } }, (_, r) => {
  pm.test("form", () => { pm.expect(r.json().body).to.equal("a=1&b=two%20words"); pm.expect(r.json().foo).to.equal("text"); });
});
