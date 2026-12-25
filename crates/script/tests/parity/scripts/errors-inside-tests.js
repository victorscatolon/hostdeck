pm.test("reference", () => { missing(); });
pm.test("custom", () => { throw new RangeError("out"); });
pm.test("after", () => {});
