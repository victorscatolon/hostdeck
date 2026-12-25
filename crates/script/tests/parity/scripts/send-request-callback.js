pm.sendRequest(pm.environment.get("base") + "/get?a=1", function (err, response) {
  pm.test("callback", () => { pm.expect(err).to.equal(null); pm.expect(response).to.have.property("code", 200); pm.expect(response.json().path).to.equal("/get?a=1"); });
  pm.environment.set("sent", response.json().path);
});
