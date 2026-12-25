// Postman gives a function that is also an object with `v4`.
const native = require("hostdeck:native");

const v4 = () => native.dynamic("$guid");
module.exports = Object.assign(() => v4(), {
  v4,
  NIL: "00000000-0000-0000-0000-000000000000",
  validate: (id) => typeof id === "string" && /^(?:[0-9a-f]{8}-[0-9a-f]{4}-[1-8][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}|0{8}(?:-0{4}){3}-0{12})$/i.test(id),
});
