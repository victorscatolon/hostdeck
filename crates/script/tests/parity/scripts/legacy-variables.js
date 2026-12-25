postman.setEnvironmentVariable("key", "value");
postman.setEnvironmentVariable("n", 5);
postman.setGlobalVariable("g", "1");
postman.clearEnvironmentVariable("old");
tests["env"] = postman.getEnvironmentVariable("key") === "value" && environment.key === "value";
tests["n"] = environment.n === "5";
tests["cleared"] = environment.old === undefined;
tests["global"] = globals.g === "1";
