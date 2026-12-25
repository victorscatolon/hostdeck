tests["method"] = request.method === "POST";
tests["url"] = request.url.indexOf("/echo") > 0;
tests["data"] = JSON.parse(request.data).hello === "world";
tests["name"] = request.name === "main";
