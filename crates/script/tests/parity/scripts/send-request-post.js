const postRequest = {
  url: pm.environment.get("base") + "/post",
  method: "POST",
  header: { "Content-Type": "application/json", "X-Foo": "bar" },
  body: { mode: "raw", raw: JSON.stringify({ key: "this is json" }) },
};
pm.sendRequest(postRequest, (error, response) => {
  pm.test("post", () => { pm.expect(error).to.equal(null); pm.expect(response.json().body).to.equal('{"key":"this is json"}'); pm.expect(response.json().foo).to.equal("bar"); });
});
