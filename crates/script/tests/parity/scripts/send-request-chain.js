const base = pm.environment.get("base");
const seen = [];
const send = (paths) => {
  if (!paths.length) return pm.test("all", () => pm.expect(seen).to.eql(["/get?n=1", "/get?n=2", "/get?n=3"]));
  pm.sendRequest(base + paths[0], (_, r) => { seen.push(r.json().path); send(paths.slice(1)); });
};
send(["/get?n=1", "/get?n=2", "/get?n=3"]);
