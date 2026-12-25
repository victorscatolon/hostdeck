tests["lodash"] = _.contains(_.pluck([{ a: 1 }, { a: 2 }], "a"), 2);
tests["crypto"] = CryptoJS.HmacSHA256("message", "key").toString() === "6e9ef29b75fffc5b7abae527d58fdadb2fe42e7219011976917343065f58ed4a";
tests["base64"] = CryptoJS.enc.Base64.stringify(CryptoJS.enc.Utf8.parse("hello")) === "aGVsbG8=";
var xml = xml2Json("<note id='1'><to>Tove</to><to>Jani</to></note>");
tests["xml"] = xml.note.to[1] === "Jani" && xml.note.$.id === "1";
tests["cheerio"] = cheerio.load("<h1>Title</h1>")("h1").text() === "Title";
