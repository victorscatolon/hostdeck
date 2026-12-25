tests["Status code is 201"] = responseCode.code === 201;
tests["Body has name"] = responseBody.has ? responseBody.has("Ana") : responseBody.indexOf("Ana") > -1;
tests["Fails"] = responseBody === "x";
tests["Header"] = postman.getResponseHeader("Content-Type").indexOf("json") > 0;
var jsonData = JSON.parse(responseBody);
tests["Name"] = jsonData.name === "Ana";
tests["Detail"] = responseCode.name === "Created" && typeof responseCode.detail === "string";
