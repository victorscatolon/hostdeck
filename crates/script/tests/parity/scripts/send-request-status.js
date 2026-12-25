pm.sendRequest(pm.environment.get("base") + "/status/404", (_, r) => {
  pm.test("404", () => { pm.expect(r).to.have.status(404); pm.expect(r).to.be.notFound; pm.expect(r.reason()).to.equal("Not Found"); });
  pm.test("fails", () => { pm.expect(r).to.have.status(200); });
});
