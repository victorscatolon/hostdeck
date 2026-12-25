// Chai with Postman's assertions. The validator of JSON schemas is only read by who uses it.
const chai = require("chai");

function Validator(options) {
  const Ajv = require("ajv");
  return new Ajv(options);
}
chai.use(require("chai-postman")(require("postman-collection"), require("lodash"), Validator));

module.exports = chai;
