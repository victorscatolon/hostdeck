total = 0;
[1, 2, 3].forEach(function (n) { total += n; });
pm.test("sum", () => { pm.expect(total).to.equal(6); });
