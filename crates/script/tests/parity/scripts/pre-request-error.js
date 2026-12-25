// ---- pre-request ----
pm.environment.set("reached", "1");
null.x;
// ---- test ----
pm.test("test still runs", () => {});
