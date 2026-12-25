(async () => {
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  await wait(5);
  pm.test("after await", () => {});
  wait(20).then(() => pm.test("last", () => pm.expect(1).to.equal(1)));
})();
