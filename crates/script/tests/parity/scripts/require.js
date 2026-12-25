pm.test("libraries", () => {
  pm.expect(require("lodash").chunk([1, 2, 3], 2)).to.eql([[1, 2], [3]]);
  pm.expect(require("moment").utc("2020-01-31").add(1, "month").format("L")).to.equal("02/29/2020");
  pm.expect(require("csv-parse/lib/sync")("a;b\n1;2", { columns: true, delimiter: ";" })).to.eql([{ a: "1", b: "2" }]);
  pm.expect(require("uuid").v4()).to.have.lengthOf(36);
  pm.expect(require("path").basename("/a/b.c")).to.equal("b.c");
  pm.expect(require("querystring").parse("a=1").a).to.equal("1");
  pm.expect(require("atob")("aGk=")).to.equal("hi");
});
