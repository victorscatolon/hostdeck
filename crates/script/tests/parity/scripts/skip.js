pm.test.skip("skipped", () => { throw new Error("never"); });
(pm.info.requestName === "main" ? pm.test.skip : pm.test)("conditional", () => {});
pm.test("runs", () => {});
