const text = pm.variables.replaceIn("{{shared}} and {{api}} and {{nope}}");
pm.test("text", () => { pm.expect(text).to.equal("from environment and v1 and {{nope}}"); });
pm.test("dynamic", () => {
  pm.expect(pm.variables.replaceIn("{{$guid}}")).to.match(/^[0-9a-f]{8}-/);
  pm.expect(Number(pm.variables.replaceIn("{{$timestamp}}"))).to.be.above(1700000000);
  pm.expect(pm.variables.replaceIn("{{$randomInt}}")).to.match(/^\d+$/);
  pm.expect(pm.variables.replaceIn("{{$randomFirstName}}")).to.not.include("{");
});
pm.environment.set("nested", "{{api}}/users");
pm.test("nested", () => { pm.expect(pm.variables.replaceIn("{{nested}}")).to.equal("v1/users"); });
