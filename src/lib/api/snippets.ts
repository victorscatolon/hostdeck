/** Ready pieces of script. Their names are in `api.pane.snippet.<id>`. */
export const SNIPPETS = {
  preRequest: [
    { id: "setVariable", code: 'pm.variables.set("name", "value");' },
    { id: "setEnvironment", code: 'pm.environment.set("name", "value");' },
    { id: "timestamp", code: 'pm.variables.set("timestamp", new Date().toISOString());' },
    { id: "addHeader", code: 'pm.request.headers.upsert({ key: "X-Request-ID", value: pm.variables.replaceIn("{{$guid}}") });' },
    { id: "sendRequest", code: 'const response = await pm.sendRequest(pm.variables.replaceIn("{{baseUrl}}/token"));\npm.environment.set("token", response.json().token);' },
    { id: "skip", code: "pm.execution.skipRequest();" },
  ],
  test: [
    { id: "status", code: 'pm.test("Status is 200", () => {\n  pm.response.to.have.status(200);\n});' },
    { id: "jsonValue", code: 'pm.test("Body has the value", () => {\n  const body = pm.response.json();\n  pm.expect(body.id).to.eql(1);\n});' },
    { id: "time", code: 'pm.test("Answers in less than 500 ms", () => {\n  pm.expect(pm.response.responseTime).to.be.below(500);\n});' },
    { id: "header", code: 'pm.test("Has a content type", () => {\n  pm.response.to.have.header("Content-Type");\n});' },
    { id: "schema", code: 'const schema = {\n  type: "object",\n  required: ["id"],\n  properties: { id: { type: "integer" } },\n};\npm.test("Body follows the schema", () => {\n  pm.response.to.have.jsonSchema(schema);\n});' },
    { id: "keepToken", code: 'pm.environment.set("token", pm.response.json().token);' },
    { id: "nextRequest", code: 'pm.execution.setNextRequest("Name of the request");' },
  ],
} as const;
